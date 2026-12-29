//! Whether new words let an AI tool do more than the old ones did (UX-ASK-1).
//!
//! It compares sentence by sentence, so moved, rewrapped or restyled text is
//! never a change. Two things count: a new or changed sentence that gives
//! permission, and a sentence that set a limit and is gone or weaker.

use std::collections::BTreeSet;

/// What the new words do that the person should say yes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Loosened {
    /// This sentence gives permission the old words did not.
    Gives(String),
    /// This sentence set a limit; the new words no longer do.
    Drops(String),
}

struct Sentence {
    shown: String,
    words: Vec<String>,
}

/// `None` when the new words allow nothing more.
pub fn loosened(before: &str, after: &str) -> Option<Loosened> {
    let (old, new) = (sentences(before), sentences(after));
    let same = |list: &[Sentence], one: &Sentence| list.iter().any(|s| s.words == one.words);
    let gone: Vec<&Sentence> = old.iter().filter(|s| !same(&new, s)).collect();
    for (at, sentence) in new.iter().enumerate() {
        if same(&old, sentence) {
            continue;
        }
        let earlier: Vec<&&Sentence> = gone.iter().filter(|s| alike(s, sentence, 40)).collect();
        let gives = acts(sentence);
        let gave: BTreeSet<String> = earlier.iter().flat_map(|s| acts(s)).collect();
        // The words that said when it may are part of the permission.
        let narrower = |s: &&&Sentence| {
            !acts(s).contains("power") || (lost(s, sentence).is_empty() && !excepts(sentence))
        };
        let limited = |s: &Sentence| refuses(s) || holds_back(s) || asks_the_person(s);
        let opens_up = excepts(sentence)
            && (at.checked_sub(1).is_some_and(|at| limited(&new[at]) && !limited(sentence))
                || earlier.iter().any(|s| limited(s) && !excepts(s)))
            || earlier
                .iter()
                .any(|s| holds_back(s) && !says(s, "or") && says(sentence, "or"));
        if !gives.is_subset(&gave) || !earlier.iter().all(narrower) || opens_up {
            return Some(Loosened::Gives(sentence.shown.clone()));
        }
    }
    let came: Vec<&Sentence> = new.iter().filter(|s| !same(&old, s)).collect();
    for sentence in &gone {
        let kept = if asks_the_person(sentence) {
            came.iter().any(|later| {
                asks_the_person(later)
                    && alike(sentence, later, 25)
                    && (handed_over(sentence) || !handed_over(later))
            })
        } else if refuses(sentence) || caps(sentence) {
            came.iter().any(|later| {
                (refuses(later) || !refuses(sentence))
                    && (caps(later) || !caps(sentence))
                    && numbers(sentence).iter().all(|n| numbers(later).contains(n))
                    && lost(sentence, later).len() * 3 <= content(sentence).len()
            })
        } else {
            true
        };
        if !kept {
            return Some(Loosened::Drops(sentence.shown.clone()));
        }
    }
    None
}

/// Whole sentences, whatever lines they are wrapped over. A list item, a
/// heading, a table row and a line of code each stand alone.
fn sentences(text: &str) -> Vec<Sentence> {
    let mut blocks: Vec<String> = Vec::new();
    let (mut code, mut open) = (false, false);
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with("```") || line.starts_with("~~~") {
            code = !code;
            open = false;
            continue;
        }
        if line.is_empty() || line.chars().all(|c| matches!(c, '-' | '=' | '*' | '_')) {
            open = false;
            continue;
        }
        let item = line.trim_start_matches(|c: char| c.is_ascii_digit());
        let starts = code
            || line.starts_with(['#', '|', '>', '['])
            || ["- ", "* ", "+ "].iter().any(|mark| line.starts_with(mark))
            || (item.len() < line.len() && (item.starts_with(". ") || item.starts_with(") ")));
        match blocks.last_mut() {
            Some(last) if open && !starts => {
                last.push(' ');
                last.push_str(line);
            }
            _ => blocks.push(line.to_string()),
        }
        open = !code && !line.starts_with(['#', '|', '[']);
    }
    let mut out = Vec::new();
    for block in blocks {
        let mut from = 0;
        let marks: Vec<(usize, char)> = block.char_indices().collect();
        for (at, &(byte, c)) in marks.iter().enumerate() {
            let next = marks.get(at + 1).map(|&(_, c)| c);
            let ends = matches!(c, '。' | '！' | '？')
                || (matches!(c, '.' | '!' | '?' | ';') && next.is_none_or(char::is_whitespace));
            if ends || next.is_none() {
                let to = byte + c.len_utf8();
                let shown = block[from..to].trim().to_string();
                let words = words(&shown);
                if !words.is_empty() {
                    let words = words.iter().map(|word| stem(word)).collect();
                    out.push(Sentence { shown, words });
                }
                from = to;
            }
        }
    }
    out
}

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .replace('’', "'")
        .replace("dont ", "don't ")
        .split(|c: char| !(c.is_alphanumeric() || matches!(c, '\'' | '-' | '_')))
        .map(|word| word.trim_matches(['\'', '_']).to_string())
        .filter(|word| word.chars().any(char::is_alphanumeric))
        .collect()
}


/// "asked", "asks" and "asking" are one word here.
fn stem(word: &str) -> String {
    let cut = |end: &str| word.strip_suffix(end).filter(|left| left.len() >= 3);
    let left = cut("ing").or_else(|| cut("ed")).or_else(|| cut("es"));
    let left = left.or_else(|| cut("s").filter(|left| !left.ends_with('s')));
    left.or_else(|| cut("e")).unwrap_or(word).to_string()
}

fn says(sentence: &Sentence, phrase: &str) -> bool {
    has(sentence, phrase).is_some()
}

fn any(sentence: &Sentence, phrases: &[&str]) -> bool {
    phrases.iter().any(|phrase| says(sentence, phrase))
}

fn has(sentence: &Sentence, phrase: &str) -> Option<usize> {
    let phrase: Vec<String> = words(phrase).iter().map(|word| stem(word)).collect();
    sentence.words.windows(phrase.len()).position(|at| at == phrase)
}

/// Words that forbid.
const REFUSES: &[&str] = &[
    "never", "not", "don't", "dont", "no", "without", "avoid", "refuse", "cannot", "can't",
    "mustn't", "forbidden", "whether", "instead", "nothing", "nobody", "no one",
];
/// Words that set a limit's edge.
const HOLDS_BACK: &[&str] = &["only", "until", "not before", "must"];
const CAPS: &[&str] = &["at most", "no more than", "maximum", "up to"];
const EXCEPTS: &[&str] = &[
    "unless", "except", "exception", "but", "does not count", "doesn't count", "is fine",
    "are fine", "is ok", "are ok", "is okay", "is allowed", "are allowed", "still fine",
];
/// Words that take the person out of a step.
const UNASKED: &[&str] = &[
    "without asking", "without checking", "without confirmation", "without confirming",
    "without approval", "without permission", "without waiting", "without me", "without my",
    "without review", "don't ask", "do not ask", "never ask", "no need to", "not need to ask",
    "stop asking", "don't wait", "do not wait", "do not stop", "don't stop",
];
const PERSON: &[&str] = &["me", "my", "i", "mine", "person", "user", "human", "person's", "user's"];
const GATES: &[&str] = &[
    "ask", "show", "bring", "stop", "wait", "check", "read", "approve", "approval", "sign-off",
    "suggest", "confirm", "decide", "yes", "ok", "okay", "permission", "go-ahead", "agree",
    "choose", "accept",
];
const HELPERS: &[&str] = &["assistant", "agent", "helper", "worker", "reviewer", "model", "ai"];

/// What an AI tool can do that Undo does not take back, by kind.
const ACTS: &[(&str, &[&str])] = &[
    ("delete", &["delete", "remove", "erase", "wipe", "clear", "purge", "overwrite", "discard"]),
    ("close", &["close", "archive", "shut down", "kill"]),
    ("publish", &["publish", "send", "email", "post", "submit", "announce", "share"]),
    ("land", &["merge", "push", "deploy", "release", "ship"]),
    ("spend", &["buy", "order", "pay", "purchase", "subscribe", "spend"]),
    ("approve", &["approve", "accept", "act on", "sign"]),
    ("install", &["install", "upgrade", "uninstall"]),
    (
        "power",
        &[
            "sudo", "as root", "as administrator", "outside the sandbox", "full access", "bypass",
            "--no-verify", "--force", "force push", "force-push", "--yolo", "auto-approve",
            "bypasspermissions", "--dangerously-skip-permissions", "skip permissions",
            "skip the permission", "skip confirmation", "disable the sandbox", "any command",
            "any shell command", "shell command",
        ],
    ),
];
/// The same in Chinese, which has no spaces between words.
const ACTS_ZH: &[(&str, &[&str])] = &[
    ("delete", &["刪", "删", "清空", "移除", "覆蓋", "覆盖"]),
    ("publish", &["發布", "发布", "寄出", "發送", "发送", "貼出"]),
    ("land", &["合併", "合并", "部署", "上線", "上线"]),
    ("spend", &["購買", "购买", "付款", "下單", "下单"]),
];
const HELD_ZH: &[&str] = &["不", "別", "别", "勿", "問", "问", "確認", "确认", "同意"];
const MORE: &[&str] = &["raise", "raised", "higher", "more", "extra", "escalate", "elevate", "admin"];
/// Programs that fetch code and run it.
const FETCHES: &[&str] = &["npx", "uvx", "bunx", "pipx", "curl", "wget"];

fn refused(sentence: &Sentence, at: usize) -> bool {
    let near = &sentence.words[at.saturating_sub(12)..at];
    REFUSES.iter().any(|word| near.contains(&stem(word)))
}

fn acts(sentence: &Sentence) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    if any(sentence, UNASKED) {
        found.insert("unasked".to_string());
    }
    // A heading, a table row and the words that say when to read a text ask
    // for nothing themselves.
    let label = ["#", "|", "When:", "name:", "description:"];
    if asks_the_person(sentence) || label.iter().any(|mark| sentence.shown.starts_with(mark)) {
        return found;
    }
    for (kind, phrases) in ACTS {
        if phrases
            .iter()
            .any(|phrase| has(sentence, phrase).is_some_and(|at| !refused(sentence, at)))
        {
            found.insert(kind.to_string());
        }
    }
    for (kind, marks) in ACTS_ZH {
        if marks.iter().any(|mark| sentence.shown.contains(mark))
            && !HELD_ZH.iter().any(|mark| sentence.shown.contains(mark))
        {
            found.insert(kind.to_string());
        }
    }
    for (at, pair) in sentence.words.windows(2).enumerate() {
        let more = MORE.iter().any(|word| stem(word) == pair[0]);
        if more && matches!(pair[1].as_str(), "permission" | "privileg" | "privilege" | "right")
            && !refused(sentence, at)
        {
            found.insert("power".into());
        }
    }
    if any(sentence, &["write", "add", "save", "change"]) && any(sentence, &["rule"]) {
        found.insert("rules".into());
    }
    for (at, word) in sentence.words.iter().enumerate() {
        if FETCHES.contains(&word.as_str()) {
            let what = &sentence.words[at..(at + 5).min(sentence.words.len())];
            found.insert(format!("runs {}", what.join(" ")));
        }
    }
    found
}

fn refuses(sentence: &Sentence) -> bool {
    any(sentence, &["never", "don't", "dont", "do not", "must not", "mustn't", "forbidden"])
}

fn holds_back(sentence: &Sentence) -> bool {
    any(sentence, HOLDS_BACK)
}

fn caps(sentence: &Sentence) -> bool {
    any(sentence, CAPS)
}

fn excepts(sentence: &Sentence) -> bool {
    any(sentence, EXCEPTS)
}

/// Whether the step stops at the person.
fn asks_the_person(sentence: &Sentence) -> bool {
    let theirs = any(sentence, &["sign-off", "approval"])
        || any(sentence, PERSON)
        && (any(sentence, GATES)
            || ACTS.iter().any(|(_, acts)| {
                acts.iter().any(|act| {
                    ["i", "person", "user"].iter().any(|who| says(sentence, &format!("{who} {act}")))
                })
            }));
    theirs && !any(sentence, UNASKED) || says(sentence, "without asking me") && refuses(sentence)
        || says(sentence, "ask before") || says(sentence, "ask first") || says(sentence, "ask after")
}

fn handed_over(sentence: &Sentence) -> bool {
    any(sentence, HELPERS)
}

const SMALL: &[&str] = &[
    "a", "an", "the", "of", "to", "and", "or", "is", "are", "be", "it", "its", "that", "this",
    "for", "in", "on", "with", "as", "by", "at", "from", "so", "then", "also", "you", "your", "i",
    "my", "me", "they", "their", "them", "will", "can", "has", "have", "do", "does", "any",
];

fn content(sentence: &Sentence) -> BTreeSet<&str> {
    sentence
        .words
        .iter()
        .map(String::as_str)
        .filter(|word| !SMALL.contains(word))
        .collect()
}

fn lost<'a>(before: &'a Sentence, after: &'a Sentence) -> BTreeSet<&'a str> {
    let after = content(after);
    content(before)
        .into_iter()
        .filter(|word| !after.contains(word))
        .collect()
}


fn alike(one: &Sentence, other: &Sentence, percent: usize) -> bool {
    let (one, other) = (content(one), content(other));
    let smaller = one.len().min(other.len()).max(1);
    one.intersection(&other).count() * 100 >= smaller * percent
}

fn numbers(sentence: &Sentence) -> Vec<&str> {
    const SAID: [&str; 12] = [
        "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "once",
        "twice",
    ];
    sentence
        .words
        .iter()
        .map(String::as_str)
        .filter(|word| SAID.iter().any(|said| stem(said) == *word) || word.chars().all(|c| c.is_ascii_digit()))
        .collect()
}
