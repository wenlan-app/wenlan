// SPDX-License-Identifier: Apache-2.0
//! What changed between two texts, short enough for a card in a chat: the
//! first changes as old and new sentences, and how many there are.

use serde::{Deserialize, Serialize};

/// The most changes a card shows; the rest are counted (UX-CHAT-29).
pub const SHOWN_CHANGES: usize = 2;
/// A sentence longer than this is cut to the words around its change.
const SENTENCE_CHARS: usize = 90;
/// Words kept on each side of the change in a cut sentence.
const WORDS_AROUND: usize = 4;
/// Both sides of a change this short fit beside the item's name.
const BRIEF_CHARS: usize = 28;
/// The largest table a comparison fills. Past it the text counts as rewritten.
const MAX_TABLE: usize = 4_000_000;

/// One change. Without `old` it was added, without `new` it was taken out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextChange {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextChanges {
    pub count: usize,
    /// The first changes, at most [`SHOWN_CHANGES`]. Empty when most of the
    /// text is new: two sentences would not say what happened.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shown: Vec<TextChange>,
    /// The words that changed, when there is one short change: "March 3 → April 14".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brief: Option<String>,
    /// "9 sentences changed, 2 added", when most of the text is new.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counts: Option<String>,
}

impl TextChanges {
    /// These changes and `later` ones to the same text, as one.
    pub fn and(mut self, later: Self) -> Self {
        let count = self.count + later.count;
        self.shown.extend(later.shown);
        self.shown.truncate(SHOWN_CHANGES);
        Self {
            count,
            // Neither fits as sentences.
            counts: self
                .shown
                .is_empty()
                .then(|| format!("{count} sentences changed")),
            shown: self.shown,
            brief: None,
        }
    }
}

/// What changed from `before` to `after`, or `None` when no sentence did (only
/// layout, spacing or source numbers).
pub fn text_changes(before: &str, after: &str) -> Option<TextChanges> {
    let (old, new) = (sentences(before), sentences(after));
    let changes = compare(&old, &new);
    from_changes(changes, old.len().max(new.len()))
}

/// Every change in whole sentences, at most `most`, where a person asked to
/// see them all.
pub fn all_text_changes(before: &str, after: &str, most: usize) -> Vec<TextChange> {
    let mut changes = compare(&sentences(before), &sentences(after));
    changes.truncate(most);
    changes
}

/// [`text_changes`] and [`all_text_changes`] where one text replaced several
/// that differ: every sentence any of `befores` had and `after` has not is
/// named once, and so is each new one.
pub fn changes_from_each(
    befores: &[String],
    after: &str,
    most: usize,
) -> (Option<TextChanges>, Vec<TextChange>) {
    let new = sentences(after);
    let mut longest = new.len();
    let mut all: Vec<TextChange> = Vec::new();
    for before in befores {
        let old = sentences(before);
        longest = longest.max(old.len());
        for change in compare(&old, &new) {
            add_change(&mut all, change);
        }
    }
    let short = from_changes(all.clone(), longest);
    all.truncate(most);
    (short, all)
}

/// Add `change` unless `all` says it already. Another old wording of the same
/// new sentence goes before it, so the new one is read once.
fn add_change(all: &mut Vec<TextChange>, change: TextChange) {
    let said = all
        .iter()
        .any(|c| change.old.is_some() && c.old == change.old);
    match all
        .iter()
        .position(|c| c.new.is_some() && c.new == change.new)
    {
        Some(_) if said || change.old.is_none() => {}
        Some(at) if all[at].old.is_none() => all[at].old = change.old,
        Some(at) => all.insert(
            at,
            TextChange {
                old: change.old,
                new: None,
            },
        ),
        None if said && change.new.is_none() => {}
        None => all.push(change),
    }
}

/// The same from the `-` and `+` lines of a rule change, which already have
/// secrets and hidden characters marked. `None` when no line has words.
pub fn signed_line_changes(lines: &[String]) -> Option<TextChanges> {
    let mut changes = Vec::new();
    let (mut gone, mut came) = (Vec::new(), Vec::new());
    for line in lines {
        let Some((sign, text)) = line.split_at_checked(1) else {
            continue;
        };
        if text.starts_with("[whitespace: ") {
            continue;
        }
        let text = plain(text);
        if text.is_empty() {
            continue;
        }
        if sign == "-" {
            if !came.is_empty() {
                pair(&mut gone, &mut came, &mut changes);
            }
            gone.push(text);
        } else {
            came.push(text);
        }
    }
    pair(&mut gone, &mut came, &mut changes);
    from_changes(changes, usize::MAX)
}

fn from_changes(changes: Vec<TextChange>, sentences: usize) -> Option<TextChanges> {
    if changes.is_empty() {
        return None;
    }
    let count = changes.len();
    if count > SHOWN_CHANGES && count.saturating_mul(2) > sentences {
        return Some(TextChanges {
            count,
            counts: Some(counts(&changes)),
            ..Default::default()
        });
    }
    let brief = match changes.as_slice() {
        [TextChange {
            old: Some(old),
            new: Some(new),
        }] => brief(old, new),
        _ => None,
    };
    Some(TextChanges {
        count,
        shown: changes.into_iter().take(SHOWN_CHANGES).map(cut).collect(),
        brief,
        counts: None,
    })
}

fn counts(changes: &[TextChange]) -> String {
    let count = |test: fn(&TextChange) -> bool| changes.iter().filter(|c| test(c)).count();
    let mut parts = Vec::new();
    for (n, what) in [
        (count(|c| c.old.is_some() && c.new.is_some()), "changed"),
        (count(|c| c.old.is_none()), "added"),
        (count(|c| c.new.is_none()), "taken out"),
    ] {
        if n == 0 {
            continue;
        }
        parts.push(match (parts.is_empty(), n) {
            (true, 1) => format!("1 sentence {what}"),
            (true, _) => format!("{n} sentences {what}"),
            (false, _) => format!("{n} {what}"),
        });
    }
    parts.join(", ")
}

/// The text's sentences, without Markdown marks and source numbers.
fn sentences(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for line in text.lines() {
        let line = plain(line);
        let mut start = 0;
        let mut chars = line.char_indices().peekable();
        while let Some((at, c)) = chars.next() {
            let end = at + c.len_utf8();
            let ends = match c {
                '。' | '！' | '？' => true,
                '.' | '!' | '?' => {
                    chars.peek().is_some_and(|(_, next)| next.is_whitespace())
                        && starts_sentence(&line[end..])
                        && !short_word_before(&line[start..at])
                }
                _ => false,
            };
            if ends {
                push(&mut found, &line[start..end]);
                start = end;
            }
        }
        push(&mut found, &line[start..]);
    }
    found
}

fn push(found: &mut Vec<String>, sentence: &str) {
    let sentence = sentence.trim();
    if sentence.chars().any(char::is_alphanumeric) {
        found.push(sentence.to_owned());
    }
}

fn starts_sentence(rest: &str) -> bool {
    rest.trim_start()
        .chars()
        .next()
        .is_some_and(|c| !c.is_lowercase())
}

/// "Dr." and "e.g." end no sentence.
fn short_word_before(text: &str) -> bool {
    let word = text.rsplit(char::is_whitespace).next().unwrap_or_default();
    word.contains('.') && word.chars().all(|c| c.is_alphabetic() || c == '.')
        || matches!(word, "Dr" | "Mr" | "Ms" | "Mrs" | "St" | "vs" | "No")
}

/// A line as it reads: no heading, list or quote mark, no source number.
fn plain(line: &str) -> String {
    let mut line = line.trim();
    loop {
        let rest = line
            .trim_start_matches(['#', '>'])
            .trim_start()
            .trim_start_matches("- ")
            .trim_start_matches("* ")
            .trim_start_matches("+ ")
            .trim_start_matches("[ ] ")
            .trim_start_matches("[x] ");
        if rest == line {
            break;
        }
        line = rest;
    }
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(open) = rest.find('[') {
        let number = rest[open + 1..]
            .find(']')
            .map(|close| &rest[open + 1..open + 1 + close])
            .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        let Some(number) = number else {
            out.push_str(&rest[..=open]);
            rest = &rest[open + 1..];
            continue;
        };
        out.push_str(rest[..open].trim_end());
        rest = &rest[open + number.len() + 2..];
    }
    out.push_str(rest);
    out.replace("**", "").trim().to_owned()
}

fn compare(old: &[String], new: &[String]) -> Vec<TextChange> {
    let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let suffix = old[prefix..]
        .iter()
        .rev()
        .zip(new[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let old = &old[prefix..old.len() - suffix];
    let new = &new[prefix..new.len() - suffix];
    let mut changes = Vec::new();
    if old.len().saturating_mul(new.len()) > MAX_TABLE {
        pair(&mut old.to_vec(), &mut new.to_vec(), &mut changes);
        return changes;
    }
    let mut table = vec![vec![0u32; new.len() + 1]; old.len() + 1];
    for i in (0..old.len()).rev() {
        for j in (0..new.len()).rev() {
            table[i][j] = if old[i] == new[j] {
                table[i + 1][j + 1] + 1
            } else {
                table[i + 1][j].max(table[i][j + 1])
            };
        }
    }
    let (mut gone, mut came) = (Vec::new(), Vec::new());
    let (mut i, mut j) = (0, 0);
    while i < old.len() || j < new.len() {
        if i < old.len() && j < new.len() && old[i] == new[j] {
            pair(&mut gone, &mut came, &mut changes);
            (i, j) = (i + 1, j + 1);
        } else if j == new.len() || i < old.len() && table[i + 1][j] >= table[i][j + 1] {
            gone.push(old[i].clone());
            i += 1;
        } else {
            came.push(new[j].clone());
            j += 1;
        }
    }
    pair(&mut gone, &mut came, &mut changes);
    changes
}

/// Sentences that changed at one place, side by side. A pair that shares no
/// word is one taken out and one added.
fn pair(gone: &mut Vec<String>, came: &mut Vec<String>, changes: &mut Vec<TextChange>) {
    let mut gone = std::mem::take(gone).into_iter();
    let mut came = std::mem::take(came).into_iter();
    loop {
        match (gone.next(), came.next()) {
            (None, None) => return,
            (Some(old), Some(new)) if !share_a_word(&old, &new) => changes.extend([
                TextChange {
                    old: Some(old),
                    new: None,
                },
                TextChange {
                    old: None,
                    new: Some(new),
                },
            ]),
            (old, new) => changes.push(TextChange { old, new }),
        }
    }
}

/// Text without spaces between words, such as Chinese, is compared by letter.
fn share_a_word(old: &str, new: &str) -> bool {
    let words = |text: &str| -> std::collections::HashSet<String> {
        text.split(|c: char| !c.is_alphanumeric())
            .flat_map(|word| {
                if word.is_ascii() {
                    vec![word.to_lowercase()]
                } else {
                    word.chars().map(String::from).collect()
                }
            })
            .filter(|word| !word.is_empty())
            .collect()
    };
    !words(old).is_disjoint(&words(new))
}

/// The words between what both sentences share at the start and at the end.
fn middle<'a>(old: &'a [&'a str], new: &'a [&'a str]) -> (usize, usize) {
    let start = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let end = old[start..]
        .iter()
        .rev()
        .zip(new[start..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    (start, end)
}

fn brief(old: &str, new: &str) -> Option<String> {
    let trim = |text: &str| {
        text.trim_end_matches(['.', ',', ';', ':', '。', '，'])
            .to_owned()
    };
    let (old, new) = (trim(old), trim(new));
    let old: Vec<_> = old.split_whitespace().collect();
    let new: Vec<_> = new.split_whitespace().collect();
    let (start, end) = middle(&old, &new);
    let part = |words: &[&str]| trim(&words[start..words.len() - end].join(" "));
    let (old, new) = (part(&old), part(&new));
    (!old.is_empty() && !new.is_empty() && old.chars().count() + new.chars().count() <= BRIEF_CHARS)
        .then(|| format!("{old} → {new}"))
}

fn cut(change: TextChange) -> TextChange {
    let clip = |words: &[&str], from: usize, to: usize| -> String {
        let to = to.min(words.len());
        let mut text = words[from.min(to)..to].join(" ");
        let mut more = to < words.len();
        if text.chars().count() > SENTENCE_CHARS {
            text = text.chars().take(SENTENCE_CHARS).collect::<String>();
            more = true;
        }
        format!(
            "{}{}{}",
            if from > 0 { "…" } else { "" },
            text.trim_end(),
            if more { "…" } else { "" }
        )
    };
    let short = |text: &str| text.chars().count() <= SENTENCE_CHARS;
    match change {
        TextChange {
            old: Some(old),
            new: Some(new),
        } if !short(&old) || !short(&new) => {
            let old: Vec<_> = old.split_whitespace().collect();
            let new: Vec<_> = new.split_whitespace().collect();
            let (start, end) = middle(&old, &new);
            let from = start.saturating_sub(WORDS_AROUND);
            TextChange {
                old: Some(clip(&old, from, old.len() - end + WORDS_AROUND)),
                new: Some(clip(&new, from, new.len() - end + WORDS_AROUND)),
            }
        }
        TextChange { old, new } => {
            let whole = |text: String| {
                let words: Vec<_> = text.split_whitespace().collect();
                clip(&words, 0, words.len())
            };
            TextChange {
                old: old.map(whole),
                new: new.map(whole),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(old: &str, new: &str) -> TextChange {
        let some = |text: &str| (!text.is_empty()).then(|| text.to_owned());
        TextChange {
            old: some(old),
            new: some(new),
        }
    }

    #[test]
    fn ux_chat_29_one_change_is_shown_as_the_old_and_the_new_sentence() {
        let before = "# Plan\n\nWe launch on March 3. Anna writes the text. [1]\n";
        let after = "# Plan\n\nWe launch on April 14. Anna writes the text. [2]\n";
        let changes = text_changes(before, after).unwrap();
        assert_eq!(changes.count, 1);
        assert_eq!(
            changes.shown,
            [change("We launch on March 3.", "We launch on April 14.")]
        );
        assert_eq!(changes.brief.as_deref(), Some("March 3 → April 14"));
        // New source numbers and new spacing alone are no change to read.
        assert_eq!(text_changes("- One. [1]\n", "* One. [2][3]\n\n"), None);
    }

    #[test]
    fn ux_chat_29_many_changes_show_two_and_a_count() {
        let page = |word: &str| -> String {
            (0..40)
                .map(|n| {
                    format!(
                        "Line {n} says {}.\n",
                        if n % 5 == 0 { word } else { "same" }
                    )
                })
                .collect()
        };
        let changes = text_changes(&page("old"), &page("new")).unwrap();
        assert_eq!(changes.count, 8);
        assert_eq!(changes.shown.len(), SHOWN_CHANGES);
        assert_eq!(
            changes.shown[1],
            change("Line 5 says old.", "Line 5 says new.")
        );
        assert_eq!((changes.brief, changes.counts), (None, None));
    }

    #[test]
    fn ux_chat_29_a_mostly_new_page_shows_only_the_counts() {
        let before = "One is old.\nTwo is old.\nThree is old.\nFour stays.\n";
        let after = "One is new.\nTwo is new.\nThree is new.\nFour stays.\nFive came.\n";
        let changes = text_changes(before, after).unwrap();
        assert!(changes.shown.is_empty());
        assert_eq!(
            changes.counts.as_deref(),
            Some("3 sentences changed, 1 added")
        );
    }

    #[test]
    fn ux_chat_29_a_long_sentence_is_cut_to_the_words_around_the_change() {
        let filler = "many plain words that say nothing new at all here ".repeat(4);
        let changes = text_changes(
            &format!("{filler}and the price is $12 a month for {filler}end."),
            &format!("{filler}and the price is $9 a month for {filler}end."),
        )
        .unwrap();
        assert_eq!(
            changes.shown,
            [change(
                "…and the price is $12 a month for many…",
                "…and the price is $9 a month for many…"
            )]
        );
        let long = "字".repeat(300);
        let added = text_changes("", &long).unwrap();
        assert_eq!(
            added.shown[0].new.as_ref().unwrap().chars().count(),
            SENTENCE_CHARS + 1
        );
    }

    #[test]
    fn ux_chat_29_a_swap_of_unrelated_sentences_is_one_out_and_one_in() {
        let changes = text_changes(
            "Keep this. Ask Ben first. Keep that. And this. And more.",
            "Keep this. Lunch moved. Keep that. And this. And more.",
        )
        .unwrap();
        assert_eq!(
            changes.shown,
            [change("Ask Ben first.", ""), change("", "Lunch moved.")]
        );
        assert_eq!(changes.brief, None);
        // Abbreviations, versions and other scripts.
        let zh = text_changes("我們三月發布。安娜寫稿。", "我們四月發布。安娜寫稿。").unwrap();
        assert_eq!(zh.shown, [change("我們三月發布。", "我們四月發布。")]);
        assert_eq!(
            sentences("Ask Dr. Ho, e.g. Monday. Use 1.2. Done"),
            ["Ask Dr. Ho, e.g. Monday.", "Use 1.2.", "Done"]
        );
    }

    #[test]
    fn ux_chat_29_rule_lines_read_the_same_way() {
        let lines = [
            "-- Keep replies under five lines.",
            "+- Keep replies under six lines.",
            "+[whitespace: \"\"]",
        ]
        .map(String::from);
        let changes = signed_line_changes(&lines).unwrap();
        assert_eq!(changes.count, 1);
        assert_eq!(changes.brief.as_deref(), Some("five → six"));
        assert_eq!(signed_line_changes(&["+[whitespace: \"\"]".into()]), None);
    }

    #[test]
    fn ux_ask_5_every_replaced_text_is_named_once() {
        let befores = [
            "Keep it. Say 80 words. Drop me.",
            "Keep it. Say 100 words.",
            "Keep it. Say 80 words. Drop me.",
        ]
        .map(String::from);
        let (short, all) = changes_from_each(&befores, "Keep it. Say 120 words.", 10);
        let olds: Vec<_> = all.iter().filter_map(|c| c.old.as_deref()).collect();
        assert_eq!(olds, ["Say 100 words.", "Say 80 words.", "Drop me."]);
        let news: Vec<_> = all.iter().filter_map(|c| c.new.as_deref()).collect();
        assert_eq!(news, ["Say 120 words."]);
        assert_eq!(short.unwrap().count, 3);
        let one = "A b c. D e f.";
        let (short, all) = changes_from_each(&[one.into()], "A b d. D e f.", 10);
        assert_eq!(short, text_changes(one, "A b d. D e f."));
        assert_eq!(all, all_text_changes(one, "A b d. D e f.", 10));
    }
}
