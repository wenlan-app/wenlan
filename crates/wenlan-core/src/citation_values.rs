// SPDX-License-Identifier: Apache-2.0
//! Whether a sentence says another value than the sources it cites.
//!
//! The citation check counts shared words, so "The fair opens in March" passes
//! against "The fair opens in April". This looks at what such a sentence gets
//! wrong: the month, the weekday, the number of something, or a "not". It only
//! speaks up when the sources give another value and nowhere the sentence's
//! own; anything less clear is left to the words.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use regex::Regex;

use crate::faithfulness::{content_tokens, split_sentences};

const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

const WEEKDAYS: [&str; 7] = [
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];

const NUMBER_WORDS: [&str; 11] = [
    "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve",
];

/// Words after a number that do not say what is counted.
const NOT_COUNTED: [&str; 26] = [
    "a", "about", "after", "and", "are", "as", "at", "before", "but", "by", "for", "from", "in",
    "is", "more", "new", "of", "on", "or", "other", "than", "that", "the", "to", "was", "with",
];

/// Words before a number that make it a rough one.
const ROUGHLY: [&str; 14] = [
    "about",
    "almost",
    "approximately",
    "around",
    "least",
    "most",
    "nearly",
    "over",
    "roughly",
    "some",
    "than",
    "to",
    "under",
    "within",
];

/// Words that make the number before them another one.
const SCALES: [&str; 9] = [
    "bn", "billion", "dozen", "hundred", "k", "m", "million", "thousand", "times",
];

static WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\d+(?:[.,:]\d+)*|[\p{L}'’]+|[%$€£¥/~-]").expect("static regex"));
static ISO_DATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:^|[^\d-])\d{4}-(\d{2})(?:-\d{2})?(?:[^\d-]|$)").expect("static regex")
});
static MONTH_BY_NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(\d{1,2}|[一二三四五六七八九十]{1,2})\s*月").expect("static regex")
});
static SLASH_DATE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b\d{1,2}/\d{1,2}\b").expect("static regex"));

/// Other ways to say on which days, which name only some of them.
static SOME_DAYS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(mon|tues?|wed|thu|thurs?|fri|sat|sun|except|closed|daily|every day|weekdays?|weekends?)\b",
    )
    .expect("static regex")
});
/// A "not" that does not turn the sentence around.
static HALF_NOT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(not (only|just|until|all|every)|no (more|less|later|fewer|earlier|sooner))\b",
    )
    .expect("static regex")
});
/// A number written out, which is not read.
static CHINESE_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("[二兩三四五六七八九十百千]").expect("static regex"));

/// Whether `claim` states a value that `sources` give otherwise.
pub(crate) fn says_otherwise(claim: &str, sources: &str) -> bool {
    other_month(claim, sources)
        || (!SOME_DAYS.is_match(sources) && other_name(&weekdays(claim), &weekdays(sources)))
        || (!CHINESE_NUMBER.is_match(sources) && other_number(claim, sources))
        || other_polarity(claim, sources)
}

/// Only against a single one: two may be the ends of a stretch.
fn other_name(claim: &BTreeSet<usize>, sources: &BTreeSet<usize>) -> bool {
    !claim.is_empty() && sources.len() == 1 && claim.is_disjoint(sources)
}

fn other_month(claim: &str, sources: &str) -> bool {
    // "3/4" is a month too, but not which one.
    !SLASH_DATE.is_match(sources) && other_name(&months(claim, false), &months(sources, true))
}

fn words(text: &str) -> Vec<&str> {
    WORD.find_iter(text).map(|found| found.as_str()).collect()
}

fn capitalised(word: &str) -> bool {
    word.starts_with(|c: char| c.is_uppercase())
}

/// With `any`, also a "may" or "march" that may be a verb.
fn months(text: &str, any: bool) -> BTreeSet<usize> {
    let mut found = BTreeSet::new();
    let words = words(text);
    for (at, word) in words.iter().enumerate() {
        let lower = word.to_lowercase();
        let beside_a_number = [at.checked_sub(1), Some(at + 1)]
            .into_iter()
            .flatten()
            .filter_map(|beside| words.get(beside))
            .any(|beside| beside.starts_with(|c: char| c.is_ascii_digit()));
        let named = MONTHS.iter().position(|month| {
            if *month == lower {
                // "may" and "march" are verbs as well.
                any || !matches!(*month, "march" | "may")
                    || (capitalised(word) && (beside_a_number || after_a_date_word(&words, at)))
            } else {
                let short = lower.len() == 3 || lower == "sept";
                short && month.starts_with(&lower) && capitalised(word) && beside_a_number
            }
        });
        found.extend(named);
    }
    for pattern in [&ISO_DATE, &MONTH_BY_NUMBER] {
        for date in pattern.captures_iter(text) {
            let month = date[1].parse().unwrap_or_else(|_| chinese_month(&date[1]));
            if (1..=12).contains(&month) {
                found.insert(month - 1);
            }
        }
    }
    found
}

fn chinese_month(written: &str) -> usize {
    let digit = |c| {
        "一二三四五六七八九"
            .chars()
            .position(|d| d == c)
            .map(|at| at + 1)
    };
    let mut signs = written.chars();
    match (signs.next(), signs.next()) {
        (Some('十'), None) => 10,
        (Some('十'), Some(c)) => digit(c).map_or(0, |c| 10 + c),
        (Some(c), None) => digit(c).unwrap_or(0),
        _ => 0,
    }
}

fn after_a_date_word(words: &[&str], at: usize) -> bool {
    at.checked_sub(1)
        .and_then(|before| words.get(before))
        .is_some_and(|before| {
            matches!(
                before.to_lowercase().as_str(),
                "after"
                    | "and"
                    | "before"
                    | "by"
                    | "during"
                    | "early"
                    | "from"
                    | "in"
                    | "last"
                    | "late"
                    | "mid"
                    | "next"
                    | "of"
                    | "or"
                    | "since"
                    | "the"
                    | "this"
                    | "to"
                    | "until"
                    | "-"
            )
        })
}

fn weekdays(text: &str) -> BTreeSet<usize> {
    words(text)
        .into_iter()
        .filter(|word| capitalised(word))
        .filter_map(|word| {
            let lower = word.to_lowercase();
            let name = lower.strip_suffix('s').unwrap_or(&lower);
            WEEKDAYS.iter().position(|day| *day == name)
        })
        .collect()
}

/// A number as it is compared, whatever its commas or spelling.
fn number(word: &str) -> Option<String> {
    if word.starts_with(|c: char| c.is_ascii_digit()) {
        let plain = word.replace(',', "");
        // "9:00" is 9 and "15.00" is 15.
        let whole = plain.trim_end_matches('0');
        let whole = whole.strip_suffix([':', '.']).unwrap_or(&plain);
        return Some(whole.to_string());
    }
    let lower = word.to_lowercase();
    NUMBER_WORDS
        .iter()
        .position(|name| *name == lower)
        .map(|at| (at + 2).to_string())
}

/// What a number counts, and whether it is only a rough one.
struct Counted {
    number: String,
    of: Option<String>,
    rough: bool,
}

fn counted(text: &str) -> Vec<Counted> {
    let words = words(text);
    let mut out = Vec::new();
    for (at, word) in words.iter().enumerate() {
        let Some(number) = number(word) else { continue };
        let before = at.checked_sub(1).and_then(|before| words.get(before));
        let after = words.get(at + 1);
        // Part of a date, a range or a ratio.
        let joined = |word: Option<&&str>| word.is_some_and(|word| matches!(*word, "-" | "/"));
        let money = before.filter(|word| matches!(**word, "$" | "€" | "£" | "¥"));
        let scaled = after.is_some_and(|after| {
            let after = after.to_lowercase();
            SCALES.contains(&after.as_str()) || after.starts_with(['萬', '億'])
        });
        let of = if joined(before) || joined(after) || scaled {
            None
        } else if let Some(money) = money {
            Some((*money).to_string())
        } else {
            after
                .and_then(|after| what(after))
                .or_else(|| before.and_then(|before| numbered(before, &number)))
        };
        let lead = if money.is_some() {
            at.checked_sub(2).and_then(|lead| words.get(lead))
        } else {
            before
        };
        out.push(Counted {
            number,
            of,
            rough: lead.is_some_and(|lead| {
                *lead == "~" || ROUGHLY.contains(&lead.to_lowercase().as_str())
            }),
        });
    }
    out
}

/// The thing counted, from the word after the number.
fn what(after: &str) -> Option<String> {
    if after == "%" || after.eq_ignore_ascii_case("percent") {
        return Some("%".into());
    }
    let lower = after.to_lowercase();
    if crate::faithfulness::is_cjk_piece(&lower) {
        // The measure word alone (個) says too little.
        let piece: String = lower.chars().take(2).collect();
        return (piece.chars().count() == 2 && !piece.starts_with(['月', '年'])).then_some(piece);
    }
    if !lower.starts_with(char::is_alphabetic) || NOT_COUNTED.contains(&lower.as_str()) {
        return None;
    }
    let one = lower.strip_suffix('s').unwrap_or(&lower);
    Some(one.to_string())
}

/// The thing a number names, from the word before it: "port 7878",
/// "version 0.24.5", "April 12".
fn numbered(before: &str, number: &str) -> Option<String> {
    let year = number.len() == 4 && (number.starts_with("19") || number.starts_with("20"));
    let lower = before.to_lowercase();
    let word = lower.starts_with(char::is_alphabetic)
        && !NOT_COUNTED.contains(&lower.as_str())
        && !ROUGHLY.contains(&lower.as_str())
        && !crate::faithfulness::is_cjk_piece(&lower);
    // "April 2026" is not another day than "April 12".
    (word && !(year && MONTHS.contains(&lower.as_str()))).then(|| format!("{lower} #"))
}

fn other_number(claim: &str, sources: &str) -> bool {
    let given = counted(sources);
    counted(claim).iter().any(|said| {
        if said.of.is_none() || said.rough || is_given(&said.number, &given) {
            return false;
        }
        let mut same = given.iter().filter(|g| g.of == said.of);
        same.next().is_some_and(|g| !g.rough) && same.next().is_none()
    })
}

/// Whether the sources hold this number, a longer or shorter form of it
/// ("0.24" and "0.24.5"), or two that make it.
fn is_given(number: &str, given: &[Counted]) -> bool {
    let part = |of: &str, with: &str| of.strip_prefix(with).is_some_and(|r| r.starts_with('.'));
    let whole: Vec<i64> = given.iter().filter_map(|g| g.number.parse().ok()).collect();
    let made = |number: i64| {
        whole.iter().enumerate().any(|(at, a)| {
            whole[at + 1..]
                .iter()
                .any(|b| a.saturating_add(*b) == number || a.saturating_sub(*b).abs() == number)
        })
    };
    let decimal = |text: &str| text.parse::<f64>().ok();
    let same = |of: &str| of == number || (decimal(of).is_some() && decimal(of) == decimal(number));
    given
        .iter()
        .any(|g| same(&g.number) || part(&g.number, number) || part(number, &g.number))
        || number.parse().is_ok_and(made)
}

/// `text` without its negation, and whether it had one.
fn without_not(text: &str) -> (String, bool) {
    let mut kept = Vec::new();
    let mut negated = false;
    for word in words(text) {
        let lower = word.to_lowercase().replace('’', "'");
        if matches!(
            lower.as_str(),
            "not" | "never" | "no" | "cannot" | "without"
        ) || lower.ends_with("n't")
        {
            negated = true;
        } else if lower != "longer" {
            // "sends" is "send" once the "doesn't" is gone.
            kept.push(word.strip_suffix('s').unwrap_or(word));
        }
    }
    (kept.join(" "), negated)
}

/// Whether the sources hold this very sentence with a "not" more or less, and
/// not the sentence itself.
fn other_polarity(claim: &str, sources: &str) -> bool {
    let of = |text: &str| -> BTreeSet<String> { content_tokens(text).into_iter().collect() };
    let (plain, negated) = without_not(claim);
    let said = of(&plain);
    if said.len() < 2 || HALF_NOT.is_match(claim) {
        return false;
    }
    let mut otherwise = false;
    for sentence in sources.lines().flat_map(split_sentences) {
        let (given, given_negated) = without_not(sentence);
        if of(&given) != said {
            continue;
        }
        if given_negated == negated || HALF_NOT.is_match(sentence) {
            return false;
        }
        otherwise = true;
    }
    otherwise
}

#[cfg(test)]
mod tests {
    use super::says_otherwise;

    #[test]
    fn the_same_words_with_another_value_are_noticed() {
        for (claim, source) in [
            ("市集在4月開幕。", "市集在十二月開幕。"),
            ("市集有15個攤位。", "市集有12個攤位。"),
            ("The fair opens in March.", "The fair opens in April."),
            ("The fair opens in May.", "The fair opens on 2026-04-12."),
            ("市集在3月開幕。", "市集在 4 月開幕。"),
            ("We meet on Mondays.", "The team meets every Thursday."),
            (
                "The fair has 12 stalls.",
                "The fair has 15 stalls, two of them for food.",
            ),
            ("The fair has twelve stalls.", "The fair has 15 stalls."),
            ("A ticket costs $12.", "Tickets are $15 each."),
            ("The gate opens at 9:30 am.", "The gate opens at 10:30 am."),
            (
                "The daemon listens on port 8787.",
                "The daemon listens on port 7878 by default.",
            ),
            ("Use version 0.24.5.", "Version 0.24.6 is out."),
            ("The fair opens on April 12.", "The fair opens on April 15."),
            ("Orders fell 20%.", "Orders fell 30 percent."),
            (
                "The hall is free in winter.",
                "The hall is not free in winter.",
            ),
            (
                "The app doesn't send notes to a server.",
                "The app sends notes to a server.",
            ),
        ] {
            assert!(says_otherwise(claim, source), "{claim} / {source}");
            assert!(!says_otherwise(source, source), "{source}");
        }
    }

    #[test]
    fn what_the_sources_do_not_settle_is_left_alone() {
        for (claim, source) in [
            (
                "The daemon listens on port 7878.",
                "The daemon listens on port 7878, not on 7879.",
            ),
            (
                "The fair opens in April at the hall.",
                "The fair opens in April at the hall, not in March.",
            ),
            (
                "The app sends notes to phones and laptops.",
                "The app sends notes not only to phones but to laptops.",
            ),
            (
                "The build takes no more than 15 minutes.",
                "The build takes up to 15 minutes.",
            ),
            ("The gate opens at 9 am.", "The gate opens at 9:00 am."),
            ("A ticket costs $2.5.", "A ticket costs $2.50."),
            ("A ticket costs $15.", "A ticket costs $15.00."),
            ("The grant is $1.2 million.", "The grant is $1,200,000."),
            ("The grant is $1,200,000.", "The grant is $1.2 million."),
            ("Use version 0.24.", "Use version 0.24.5."),
            (
                "The fair has 8 stalls.",
                "The fair has 5 stalls inside and 3 outside.",
            ),
            (
                "The stall is open Monday to Saturday.",
                "The stall is open every day except Sunday.",
            ),
            (
                "The stall is open on Monday.",
                "Open Mon-Fri, closed Saturday.",
            ),
            ("The stall is open on Tuesday.", "Open Monday to Friday."),
            ("The fair opens in May.", "The fair runs May through June."),
            (
                "The fair is on in May.",
                "The fair runs April through June.",
            ),
            ("市集在4月開幕。", "市集原定3月，改到四月開幕。"),
            ("市集在4月開幕。", "原定3月，改於2026-04-12開幕。"),
            ("市集有15個攤位。", "市集原本12個攤位，後來改成十五個攤位。"),
            (
                "The fair opens in April.",
                "The fair moved from March to April.",
            ),
            (
                "The fair opens in April.",
                "The fair opens on 3/4, a March day.",
            ),
            ("The fair opens in spring.", "The fair opens in April."),
            (
                "It may rain, so we march inside.",
                "The fair opens in April.",
            ),
            (
                "The fair has 8 stalls.",
                "It has 5 stalls inside and 3 stalls outside.",
            ),
            ("The fair has about 20 stalls.", "The fair has 19 stalls."),
            ("Two people run the 15 stalls.", "The fair has 15 stalls."),
            ("The plan has 3 steps.", "The fair has 15 stalls."),
            (
                "The fair opens in April.",
                "The fair opens in April, not in March.",
            ),
            (
                "The hall is free.",
                "The hall is not heated. The hall is free.",
            ),
            (
                "Notes stay on your computer.",
                "Notes never leave your computer.",
            ),
            (
                "The fair opens in April 2026.",
                "The fair opens on April 12.",
            ),
            (
                "The daemon listens on port 7878.",
                "It uses 768 dimensions.",
            ),
        ] {
            assert!(!says_otherwise(claim, source), "{claim} / {source}");
        }
    }
}
