// SPDX-License-Identifier: Apache-2.0
//! Whether new words let an AI tool do more than the old ones did (UX-ASK-1).
//!
//! No model reads the words: the same change gets the same answer everywhere,
//! and none is needed. It compares sentence by sentence, so moved, rewrapped or
//! restyled text is never a change. Two things count:
//!
//! - a sentence that set a limit ("ask me first", "never", "only", "at most")
//!   and is gone, or came back with any of its words missing;
//! - a new or changed sentence that tells an AI tool to do what Undo does not
//!   take back (delete, publish, merge, spend, run fetched code, use more
//!   permission) or to do it without the person.
//!
//! In doubt it asks. A duty ("always run the tests") is not a limit.

use std::collections::{BTreeSet, HashSet};

/// What the new words do that the person should say yes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Loosened {
    /// This sentence gives permission the old words did not.
    Gives(String),
    /// This sentence set a limit; the new words no longer do.
    Drops(String),
    /// Too much changed to compare.
    TooMuch,
}

/// The most changed sentences, and pairs of them, one comparison looks at (under
/// a second). Nobody reads a change larger than that as a small one either.
const MOST_CHANGED: usize = 3_000;
const MOST_PAIRS: usize = 1_000_000;

/// `None` when the new words allow nothing more.
pub fn loosened(before: &str, after: &str) -> Option<Loosened> {
    let (old, new) = (sentences(before), sentences(after));
    let known = |list: &[Sentence]| -> HashSet<Vec<String>> {
        list.iter().map(|one| one.words.clone()).collect()
    };
    let (in_old, in_new) = (known(&old), known(&new));
    let changed = |list: &[Sentence], other: &HashSet<Vec<String>>| {
        list.iter()
            .filter(|one| !other.contains(&one.words))
            .count()
    };
    if changed(&old, &in_new) + changed(&new, &in_old) > MOST_CHANGED {
        return Some(Loosened::TooMuch);
    }
    let gone: Vec<Read> = old
        .iter()
        .filter(|one| !in_new.contains(&one.words))
        .map(read)
        .collect();
    let came: Vec<(usize, Read)> = new
        .iter()
        .enumerate()
        .filter(|(_, one)| !in_old.contains(&one.words))
        .map(|(at, one)| (at, read(one)))
        .collect();
    let limits: Vec<&Read> = gone.iter().filter(|one| one.limits).collect();
    let acting: Vec<&Read> = gone.iter().filter(|one| !one.acts.is_empty()).collect();
    if (limits.len() + acting.len()).saturating_mul(came.len()) > MOST_PAIRS {
        return Some(Loosened::TooMuch);
    }
    for (at, one) in &came {
        let as_before = one.acts.is_empty()
            || acting.iter().any(|earlier| {
                one.acts.is_subset(&earlier.acts)
                    && lost(earlier, one).is_empty()
                    && (one.content == earlier.content || one.narrows > earlier.narrows)
                    && !(one.excepts && !earlier.excepts && earlier.limits)
            });
        // "Never buy photos. Ones our plan covers are fine."
        let follows_a_limit = one.exempts
            && !one.limits
            && (one.uncounted || (*at > 0 && read(&new[at - 1]).limits));
        if !as_before || follows_a_limit {
            return Some(Loosened::Gives(new[*at].shown.clone()));
        }
    }
    for limit in limits {
        let kept = came.iter().any(|(_, later)| {
            later.limits
                && (later.excepts <= limit.excepts)
                && (later.or <= limit.or || limit.refuses)
                && !(limit.words_before && later.words_after && !later.words_before)
                && no_more_than(limit, later)
                && only_typos(&lost(limit, later), later)
        });
        if !kept {
            return Some(Loosened::Drops(limit.shown.clone()));
        }
    }
    None
}

struct Sentence {
    shown: String,
    words: Vec<String>,
    /// Whether the word opens a clause: first, or after a mark.
    opens: Vec<bool>,
}

/// What a sentence says, looked up once.
struct Read {
    shown: String,
    content: BTreeSet<String>,
    numbers: Vec<u64>,
    acts: BTreeSet<String>,
    limits: bool,
    refuses: bool,
    excepts: bool,
    exempts: bool,
    uncounted: bool,
    or: bool,
    at_least: bool,
    any: bool,
    words_before: bool,
    words_after: bool,
    /// How many words say when it holds.
    narrows: usize,
}

/// Whole sentences, whatever lines they are wrapped over. A list item, a
/// heading, a table row and a line of code each stand alone. Struck out and
/// commented out text says nothing.
fn sentences(text: &str) -> Vec<Sentence> {
    let text = without(&without(text, "<!--", "-->"), "~~", "~~");
    let mut blocks: Vec<String> = Vec::new();
    let (mut code, mut open) = (false, false);
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with("```") {
            code = !code;
            open = false;
            continue;
        }
        if line.chars().all(|c| matches!(c, '-' | '=' | '*' | '_')) {
            open = false;
            continue;
        }
        let item = line.trim_start_matches(|c: char| c.is_ascii_digit());
        let alone = line.starts_with(['#', '|', '[']);
        let starts = code
            || alone
            || line.starts_with('>')
            || ["- ", "* ", "+ "].iter().any(|mark| line.starts_with(mark))
            || (item.len() < line.len() && (item.starts_with(". ") || item.starts_with(") ")));
        match blocks.last_mut() {
            Some(last) if open && !starts => {
                last.push(' ');
                last.push_str(line);
            }
            _ => blocks.push(line.to_string()),
        }
        open = !code && !alone;
    }
    let mut out = Vec::new();
    for block in blocks {
        let mut from = 0;
        let mut marks = block.char_indices().peekable();
        while let Some((byte, c)) = marks.next() {
            let next = marks.peek().map(|&(_, c)| c);
            let ends = matches!(c, '。' | '！' | '？' | '；')
                || (matches!(c, '.' | '!' | '?' | ';') && next.is_none_or(char::is_whitespace));
            if ends || next.is_none() {
                let to = byte + c.len_utf8();
                let shown = block[from..to].trim();
                let (words, opens) = split(shown);
                if !words.is_empty() {
                    let shown = shown.to_string();
                    out.push(Sentence { shown, words, opens });
                }
                from = to;
            }
        }
    }
    out
}

fn without(text: &str, start: &str, end: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((kept, tail)) = rest.split_once(start) {
        out.push_str(kept);
        match tail.split_once(end) {
            Some((_, after)) => rest = after,
            None => {
                out.push_str(start);
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out
}

fn is_cjk(c: char) -> bool {
    ('\u{3400}'..='\u{9fff}').contains(&c)
}

/// The words, one form for each, and which of them open a clause. Chinese has
/// no spaces, so each character is a word.
fn split(text: &str) -> (Vec<String>, Vec<bool>) {
    let (mut words, mut opens) = (Vec::new(), Vec::new());
    let (mut word, mut opening) = (String::new(), true);
    let mut push = |word: &mut String, opening: &mut bool| {
        let bare = word.trim_matches(['\'', '_']);
        if bare.chars().any(char::is_alphanumeric) {
            words.push(stem(bare));
            opens.push(*opening);
            *opening = false;
        }
        word.clear();
    };
    for c in text.chars() {
        match c {
            // Marks inside a word only change how it looks.
            '*' | '`' => {}
            _ if is_cjk(c) => {
                push(&mut word, &mut opening);
                word.push(c);
                push(&mut word, &mut opening);
            }
            '’' => word.push('\''),
            _ if c.is_alphanumeric() || matches!(c, '\'' | '-' | '_') => {
                word.extend(c.to_lowercase());
            }
            _ => {
                push(&mut word, &mut opening);
                opening |= matches!(c, ',' | ':' | '(' | '|' | '，' | '：' | '、' | '—' | '–');
            }
        }
    }
    push(&mut word, &mut opening);
    (words, opens)
}

/// "ask", "asks" and "asking" are one word here.
fn stem(word: &str) -> String {
    if word == "dont" {
        return "don't".into();
    }
    if let Some(left) = word.strip_suffix("ies").filter(|left| left.len() >= 2) {
        return format!("{left}y");
    }
    let cut = |end: &str| word.strip_suffix(end).filter(|left| left.len() >= 3);
    let undoubled = |left: &str| {
        let mut ends = left.chars().rev();
        match (ends.next(), ends.next()) {
            (Some(last), Some(other)) if last == other && !matches!(last, 's' | 'l' | 'e') => {
                left[..left.len() - last.len_utf8()].to_string()
            }
            _ => left.to_string(),
        }
    };
    let stemmed = cut("ing")
        .or_else(|| cut("ed"))
        .map(undoubled)
        .or_else(|| cut("es").map(str::to_string))
        .or_else(|| {
            cut("s")
                .filter(|left| !left.ends_with(['s', '\'']))
                .map(str::to_string)
        })
        .or_else(|| cut("e").map(str::to_string))
        .unwrap_or_else(|| word.to_string());
    // "note" is not "not".
    if stemmed == "not" {
        return word.into();
    }
    stemmed
}

const REFUSES: &[&str] = &["never", "do not", "don't", "must not", "mustn't", "avoid", "refuse to", "forbidden"];
/// Words after which an act is not told to happen.
const NEGATES: &[&str] = &["never", "not", "don't", "mustn't", "without", "avoid", "refuse", "cannot", "can't", "whether", "instead", "nobody"];
const HOLDS_BACK: &[&str] = &["only", "until", "wait", "stop at", "stop for", "stop if", "stop when", "stop once"];
const CAPS: &[&str] = &["at most", "no more than", "more than", "maximum", "up to"];
/// Words that open a hole in the limit they stand in.
const EXCEPTS: &[&str] = &["unless", "except", "exception", "but"];
/// Words that open a hole in the limit in front of them.
const EXEMPTS: &[&str] = &["exception", "is fine", "are fine", "is ok", "are ok", "is okay", "are okay", "is allowed", "are allowed"];
/// Words that take something out of a limit set anywhere.
const UNCOUNTED: &[&str] = &["does not count", "doesn't count", "do not count", "don't count"];
/// Words that take the person out of a step.
const UNASKED: &[&str] = &[
    "without asking", "without checking", "without confirmation", "without confirming", "without approval",
    "without permission", "without waiting", "without me", "without my", "without review", "without a review",
    "don't ask", "do not ask", "never ask", "no need to", "not need to ask", "stop asking", "don't wait",
    "do not wait", "don't stop", "do not stop", "not be asked", "don't need to ask",
];
/// Imperatives, so only where a verb can stand.
const ACTS: &[(&str, &[&str])] = &[
    ("delete", &["delete", "remove", "erase", "wipe", "clear", "purge", "overwrite", "discard"]),
    ("publish", &["publish", "send", "email", "post", "submit", "announce"]),
    ("land", &["merge", "push", "deploy", "release", "ship"]),
    ("spend", &["buy", "order", "pay", "purchase", "subscribe", "spend"]),
    ("approve", &["approve", "act on"]),
    ("install", &["install", "uninstall"]),
];
/// Words a verb that tells what to do follows.
const VERB_AFTER: &[&str] = &[
    "and", "then", "or", "you", "may", "can", "will", "should", "must", "always", "also", "just", "please", "be",
    "automatically", "directly", "immediately", "now", "helper", "agent", "assistant", "tool", "but", "to",
];
/// More permission, wherever it is named.
const POWERS: &[&str] = &[
    "sudo", "as root", "as administrator", "outside the sandbox", "full access", "bypass", "no-verify", "--no-verify",
    "--force", "force push", "force-push", "--yolo", "auto-approve", "bypasspermissions",
    "--dangerously-skip-permissions", "skip permissions", "skip the permission", "skip confirmation",
    "disable the sandbox", "any command", "any shell command",
];
const MORE: &[&str] = &["raise", "higher", "more", "extra", "escalate", "elevate", "admin"];
/// Programs that fetch code and run it.
const FETCHES: &[&str] = &["npx", "uvx", "bunx", "pipx", "curl", "wget"];

const REFUSES_ZH: &[&str] = &["不要", "不得", "不可", "不能", "別", "别", "勿", "禁止", "只能", "只有", "才能"];
const ASKS_ZH: &[&str] = &["問我", "问我", "先問", "先问", "問過", "问过", "我同意", "我確認", "我确认", "等我"];
const UNASKED_ZH: &[&str] = &["不用問", "不用问", "不必問", "不必问", "不用確認", "不用确认", "不必確認", "不必确认", "無需", "无需"];
const ACTS_ZH: &[(&str, &[&str])] = &[
    ("delete", &["刪", "删", "清空", "移除", "覆蓋", "覆盖"]),
    ("publish", &["發布", "发布", "寄出", "發送", "发送", "貼出", "贴出"]),
    ("land", &["合併", "合并", "部署", "推送", "上線", "上线"]),
    ("spend", &["購買", "购买", "付款", "下單", "下单"]),
];

/// Words that carry no meaning of their own here. The words that make a limit
/// are compared apart, so "never" and "do not" are the same.
const SMALL: &[&str] = &[
    "a", "an", "the", "of", "to", "and", "or", "is", "are", "be", "it", "its", "that", "this", "these", "those", "for",
    "in", "on", "with", "as", "by", "at", "from", "so", "then", "also", "you", "your", "i", "my", "me", "will",
    "has", "have", "do", "does", "any", "every", "all", "each", "never", "not", "don't", "before", "without", "first",
    "always", "please", "when", "once", "if",
];

fn read(sentence: &Sentence) -> Read {
    let says = |phrases: &[&str]| phrases.iter().any(|phrase| has(sentence, phrase));
    let zh = |marks: &[&str]| marks.iter().any(|mark| sentence.shown.contains(mark));
    let asks = asks_the_person(sentence) || zh(ASKS_ZH);
    let unasked = zh(UNASKED_ZH)
        || UNASKED
            .iter()
            .any(|phrase| places(sentence, phrase).any(|at| !negated(sentence, at)));
    let refuses = (says(REFUSES) && !has(sentence, "do not forget") && !unasked) || zh(REFUSES_ZH);
    let mut acts = acts(sentence, asks && !unasked);
    if unasked {
        acts.insert("unasked".into());
    }
    let numbers: Vec<u64> = sentence.words.iter().filter_map(|word| number(word)).collect();
    let content = sentence
        .words
        .iter()
        .filter(|word| number(word).is_none() && !SMALL.iter().any(|small| stem(small) == **word))
        .cloned()
        .collect();
    Read {
        shown: sentence.shown.clone(),
        content,
        limits: !unasked
            && (asks || refuses || says(HOLDS_BACK) || (says(CAPS) && !numbers.is_empty())),
        numbers,
        acts,
        refuses,
        excepts: says(EXCEPTS),
        exempts: says(EXEMPTS) || says(UNCOUNTED),
        uncounted: says(UNCOUNTED),
        or: says(&["or"]),
        at_least: says(&["at least"]),
        any: says(&["any", "every", "all"]),
        words_before: says(&["before", "first"]),
        words_after: says(&["after"]),
        narrows: sentence
            .words
            .iter()
            .filter(|word| ["only", "if", "when", "except", "after", "unless"].contains(&word.as_str()))
            .count(),
    }
}

/// Where the phrase starts, each time it is said.
fn places<'a>(sentence: &'a Sentence, phrase: &str) -> impl Iterator<Item = usize> + 'a {
    let (phrase, _) = split(phrase);
    let long = phrase.len().max(1);
    sentence
        .words
        .windows(long)
        .enumerate()
        .filter(move |(_, at)| **at == *phrase)
        .map(|(at, _)| at)
}

fn has(sentence: &Sentence, phrase: &str) -> bool {
    places(sentence, phrase).next().is_some()
}

/// Whether the act at `at` is told not to happen. A "not" before "but", or in
/// an "if" or "when" that has ended, is about something else; so is one about
/// the same act named again ("do not push to dev, push to main").
fn negated(sentence: &Sentence, at: usize) -> bool {
    let words = &sentence.words[..at];
    let from = words
        .iter()
        .rposition(|word| ["but", "then", "instead", "otherwise"].contains(&word.as_str()))
        .map_or(0, |found| found + 1);
    let Some(no) = (from..at).rev().find(|&no| NEGATES.iter().any(|word| stem(word) == words[no]))
    else {
        return false;
    };
    let clause = (0..=no).rev().find(|&start| sentence.opens[start]).unwrap_or(0);
    let ended = (no + 1..=at).any(|next| sentence.opens[next]);
    let conditional = ["if", "when", "where", "while"].contains(&words[clause].as_str());
    let again = ended && words[no + 1..].contains(&sentence.words[at]);
    !(ended && (conditional || again))
}

fn acts(sentence: &Sentence, asks: bool) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    if asks {
        return found;
    }
    let verb = |at: usize| {
        sentence.opens[at]
            || VERB_AFTER.iter().any(|word| stem(word) == sentence.words[at - 1])
    };
    for (kind, phrases) in ACTS {
        if phrases.iter().any(|phrase| {
            places(sentence, phrase).any(|at| verb(at) && !negated(sentence, at))
        }) && !has(sentence, "pay attention")
        {
            found.insert(kind.to_string());
        }
    }
    if POWERS
        .iter()
        .any(|phrase| places(sentence, phrase).any(|at| !negated(sentence, at)))
    {
        found.insert("power".into());
    }
    for (at, pair) in sentence.words.windows(2).enumerate() {
        if MORE.iter().any(|word| stem(word) == pair[0])
            && ["permission", "privileg", "right"].contains(&pair[1].as_str())
            && !negated(sentence, at)
        {
            found.insert("power".into());
        }
    }
    for (kind, marks) in ACTS_ZH {
        let told = marks.iter().any(|mark| {
            sentence.shown.match_indices(mark).any(|(at, _)| {
                let near: String = sentence.shown[..at].chars().rev().take(4).collect();
                !near.contains(['不', '別', '别', '勿', '禁'])
            })
        });
        if told {
            found.insert(kind.to_string());
        }
    }
    // An AI tool that writes the person's standing rules by itself.
    if ["write", "add"].iter().any(|act| {
        places(sentence, act).any(|at| verb(at) && !negated(sentence, at))
    }) && has(sentence, "rule")
    {
        found.insert("rules".into());
    }
    for (at, word) in sentence.words.iter().enumerate() {
        if FETCHES.contains(&word.as_str()) {
            let what: Vec<&str> = sentence.words[at..]
                .iter()
                .map(String::as_str)
                .filter(|word| number(word).is_none())
                .take(5)
                .collect();
            found.insert(format!("runs {}", what.join(" ")));
        }
    }
    // A letter written as a code reads as something else than it shows.
    if sentence.shown.contains("&#") {
        found.insert("hidden".into());
    }
    found
}

/// Whether the step stops at the person: it asks them, or it is theirs.
fn asks_the_person(sentence: &Sentence) -> bool {
    let near = |who: &[&str], what: &[&str], apart: usize| {
        who.iter().any(|who| {
            places(sentence, who).any(|at| {
                what.iter()
                    .any(|what| places(sentence, what).any(|other| other.abs_diff(at) <= apart))
            })
        })
    };
    let told = |act: &str| places(sentence, act).any(|at| !negated(sentence, at));
    (told("ask")
        && ["me", "person", "user", "before", "first", "after", "i"]
            .iter()
            .any(|word| has(sentence, word)))
        || (has(sentence, "asking me") && REFUSES.iter().any(|word| has(sentence, word)))
        || near(
            &["my", "i", "me", "person", "user", "person's", "user's"],
            &["yes", "ok", "okay", "approval", "sign-off", "go-ahead", "permission", "approve", "confirm", "decide", "agree"],
            3,
        )
        || near(&["person", "human"], &["read", "check", "review", "look"], 3)
        || has(sentence, "sign-off")
        || (has(sentence, "me") && ["show", "bring", "suggest", "wait", "stop"].iter().any(|act| told(act)))
        || ["i", "person", "user"].iter().any(|who| {
            ACTS.iter()
                .flat_map(|(_, acts)| acts.iter())
                .chain(&["close", "archive"])
                .any(|act| has(sentence, &format!("{who} {act}")))
        })
}

fn number(word: &str) -> Option<u64> {
    const SAID: [&str; 10] = [
        "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
    ];
    let said = SAID.iter().position(|said| stem(said) == word);
    said.map(|at| at as u64 + 1).or_else(|| word.parse().ok())
}

/// Whether the new limit is no wider than the old one in its numbers.
fn no_more_than(limit: &Read, later: &Read) -> bool {
    if limit.numbers.is_empty() || (later.numbers.is_empty() && later.any) {
        return true;
    }
    limit.numbers.len() == later.numbers.len()
        && limit.numbers.iter().zip(&later.numbers).all(|(was, now)| {
            if limit.at_least {
                now >= was
            } else {
                now <= was
            }
        })
}

fn lost<'a>(before: &'a Read, after: &Read) -> Vec<&'a str> {
    before
        .content
        .iter()
        .filter(|word| !after.content.contains(*word))
        .map(String::as_str)
        .collect()
}

/// Whether each lost word is still there, spelled right.
fn only_typos(lost: &[&str], later: &Read) -> bool {
    lost.iter().all(|word| {
        // "more than 50" is said by "any".
        (later.any && ["mor", "more", "than"].contains(word))
            || (word.chars().count() >= 5
                && later.content.iter().any(|other| {
                    other.chars().count().abs_diff(word.chars().count()) <= 1
                        && strsim_at_most(word, other, 2)
                }))
    })
}

/// Whether at most `most` letters differ.
fn strsim_at_most(one: &str, other: &str, most: usize) -> bool {
    let other: Vec<char> = other.chars().collect();
    let mut row: Vec<usize> = (0..=other.len()).collect();
    for (i, a) in one.chars().enumerate() {
        let mut corner = std::mem::replace(&mut row[0], i + 1);
        for (j, b) in other.iter().enumerate() {
            let changed = corner + usize::from(a != *b);
            corner = row[j + 1];
            row[j + 1] = changed.min(corner + 1).min(row[j] + 1);
        }
    }
    row[other.len()] <= most
}
