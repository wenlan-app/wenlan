// SPDX-License-Identifier: Apache-2.0
//! A Brief item as a person reads it when the night has not written its plain
//! line yet (UX-SPACE-2): the AI's own words with PR and issue numbers, commit
//! ids, branch and worktree names and session ids taken out together with the
//! small lead-in that only pointed at them ("in", "see", "built on"), paths
//! shortened to their last part, then cut to a short first sentence. A
//! sentence the cleaning would leave with a hole is kept as written: a visible
//! id beats a broken sentence. Display only: the Brief text itself, and what an
//! AI tool reads, are never changed.
//!
//! Keep in step with app/ui/components/memory/space-detail/briefText.ts; both are
//! tested against briefText.fixtures.json.

use regex::{Captures, Regex};
use std::sync::LazyLock;

/// `\b` and `\w` are ASCII here, as in the web copy (briefText.ts).
fn re(pattern: &str) -> Regex {
    let pattern = pattern
        .replace(r"\b", r"(?-u:\b)")
        .replace(r"\w", "a-zA-Z0-9_");
    Regex::new(&pattern).expect("brief text pattern")
}

fn is_cjk(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}')
}

/// Select one unambiguous open item matching every topic term.
pub fn topic_item<'a>(
    brief: &'a wenlan_types::Brief,
    topic: Option<&str>,
) -> Option<&'a wenlan_types::BriefItem> {
    fn terms(text: &str) -> Vec<String> {
        text.split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(str::to_lowercase)
            .collect()
    }
    let query = terms(topic?);
    if query.is_empty() {
        return None;
    }
    let mut matches = brief.active.iter().chain(&brief.backlog).filter(|item| {
        let mut words = terms(&item.text);
        words.extend(terms(item.details.as_deref().unwrap_or_default()));
        query.iter().all(|term| {
            words.iter().any(|word| {
                if term.chars().all(is_cjk) && term.chars().count() >= 2 {
                    word.contains(term)
                } else {
                    word == term
                }
            })
        })
    });
    let item = matches.next()?;
    if matches.next().is_some() {
        None
    } else {
        Some(item)
    }
}

fn is_hex_id(token: &str) -> bool {
    (7..=40).contains(&token.len())
        && token.chars().all(|c| c.is_ascii_hexdigit())
        && token.chars().any(|c| c.is_ascii_digit())
        && token.chars().any(|c| c.is_ascii_alphabetic())
}

/// A keyword's name that is a reference, not a word or a bare number.
fn looks_like_ref_name(name: &str) -> bool {
    !name.chars().all(|c| c.is_ascii_digit())
        && name
            .chars()
            .any(|c| c.is_ascii_digit() || matches!(c, '/' | '-' | '_'))
}

static PART_SLASH_NAME: LazyLock<Regex> = LazyLock::new(|| re(r"^[\w.@-]+/[\w./@-]+$"));

const ARCHES: &[&str] = &[
    "x86_64", "x86-64", "x86", "aarch64", "arm64", "amd64", "i386", "i686", "armv7", "armv8",
    "ppc64le", "s390x", "riscv64", "wasm32",
];

/// Branch prefixes people and tools use; a name after one is a branch.
const BRANCH_PREFIXES: &[&str] = &[
    "claude",
    "codex",
    "fix",
    "feat",
    "feature",
    "chore",
    "ux",
    "hotfix",
    "bugfix",
    "refactor",
    "docs",
    "test",
    "tests",
    "release",
    "dependabot",
    "renovate",
];

fn is_arch(segment: &str) -> bool {
    ARCHES.contains(&segment.to_ascii_lowercase().as_str())
}

/// A hyphenated plain word: "client-side", "server-side".
fn is_hyphenated_word(segment: &str) -> bool {
    segment.contains('-')
        && segment
            .split('-')
            .all(|w| !w.is_empty() && w.chars().all(|c| c.is_ascii_alphabetic()))
}

/// "owner/name" that is a reference, not a pair of words ("macOS/Windows",
/// "read/write", "and/or"): a segment has a digit, "-" or "_", or there are
/// two or more slashes.
fn looks_like_slash_ref(part: &str) -> bool {
    if !PART_SLASH_NAME.is_match(part) {
        return false;
    }
    let segments: Vec<&str> = part.split('/').collect();
    if segments.len() > 2 {
        return true;
    }
    if segments
        .iter()
        .all(|s| s.chars().all(|c| c.is_ascii_digit()))
    {
        return false;
    }
    // "client-side/server-side" and "x86_64/aarch64" are pairs of words.
    if segments.iter().all(|s| is_hyphenated_word(s)) || segments.iter().any(|s| is_arch(s)) {
        return false;
    }
    segments.iter().any(|s| {
        s.chars()
            .any(|c| c.is_ascii_digit() || matches!(c, '-' | '_'))
    })
}

/// A branch name: "claude/x", "fix/x", or "owner/name" with a digit and a "-"
/// or "_"; never a file path or a URL.
fn looks_like_branch(token: &str) -> bool {
    if token.to_ascii_lowercase().starts_with("claude/") {
        return true;
    }
    let extension = token.rsplit_once('.').is_some_and(|(_, ext)| {
        (1..=5).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_alphabetic())
    });
    if token.split('/').count() != 2 || extension || !PART_SLASH_NAME.is_match(token) {
        return false;
    }
    let first = token.split('/').next().unwrap_or("").to_ascii_lowercase();
    BRANCH_PREFIXES.contains(&first.as_str())
        || (looks_like_slash_ref(token)
            && token.chars().any(|c| c.is_ascii_digit())
            && token.chars().any(|c| matches!(c, '-' | '_')))
}

// ---- Paths ------------------------------------------------------------------

static ABSOLUTE_PATH: LazyLock<Regex> =
    LazyLock::new(|| re(r"(^|[\s(])((?:~|[A-Za-z]:)?(?:[\\/][^\s\\/,;:)\]]+){2,}[\\/]?)"));
static PATH_START: LazyLock<Regex> = LazyLock::new(|| re(r"^(?:~|[A-Za-z]:[\\/]|/)"));

/// A path to its last folder or file name: /Users/me/Repos/wenlan -> wenlan.
fn short_path(path: &str) -> String {
    path.trim_end_matches(['\\', '/'])
        .rsplit(['\\', '/'])
        .find(|part| !part.is_empty())
        .unwrap_or(path)
        .to_string()
}

/// Only absolute paths shorten; URLs and relative paths stay as written.
fn shorten_paths(text: &str) -> String {
    ABSOLUTE_PATH
        .replace_all(text, |caps: &Captures| {
            let path = &caps[2];
            if PATH_START.is_match(path) && !path.contains("://") {
                format!("{}{}", &caps[1], short_path(path))
            } else {
                caps[0].to_string()
            }
        })
        .into_owned()
}

// ---- Finding references -----------------------------------------------------

/// Words that only point at the reference after them, taken out with it.
const LEAD: &str = r"(?:\b(?:[Bb]uilt\s+on|[Ss]ee|[Aa]t|[Ii]n|[Oo]n|[Tt]o|[Vv]ia)\s+)?";

const NUM_TAIL: &str = r"(?:\s*[\x{2013}\x{2014}-]\s*|\s+to\s+)#?[0-9]+";

/// A label always carries its number or letter: "PR #12", "PR 12", "PR B",
/// "issue #5", "#1588", and ranges of them ("PRs #1507-#1511", "PR 12 to 14").
/// A bare "PR" is a word. "PRs 12, 13 and 14" and "PR A and PR B" are each
/// one run.
fn label_item() -> String {
    format!(
        r"(?:\bPRs?\s*#?[0-9]+(?:{NUM_TAIL})?(?:(?:\s*,\s*(?:and\s+)?|\s+and\s+|\s*&\s*)#?[0-9]+(?:{NUM_TAIL})?)*\b|\bPR\s+[A-Z]\b|\b(?:[Ii]ssues?|[Pp]ull\s+[Rr]equests?)\s*#[0-9]+|#[0-9]{{2,}}(?:{NUM_TAIL})?\b)"
    )
}

/// A run is joined by ",", "and", "&" or "+". "PR #798 and more" is one run:
/// "and more" only points at further references.
const LABEL_SEP: &str = r"(?:\s*,\s*(?:and\s+)?|\s+and\s+|\s*[&+]\s*)";

fn label_run() -> String {
    let item = label_item();
    format!(r"{item}(?:{LABEL_SEP}{item})*(?:\s+and\s+(?:more|others)\b)?")
}

/// "Release PR #12" goes whole: a bare "Release" would be left behind.
static LABEL_REF: LazyLock<Regex> =
    LazyLock::new(|| re(&format!(r"{LEAD}(?:\b[Rr]elease\s+)?{}", label_run())));
static LABEL_RUN: LazyLock<Regex> = LazyLock::new(|| re(&label_run()));
static KEYWORD_REF: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)(?:\b(?:[Bb]uilt\s+on|[Ss]ee|[Aa]t|[Tt]o|[Vv]ia)\s+)?(?:\b((?:on|in)\s+))?(?:the\s+)?\b(branch|worktree|session|head|commit)[:\s]+(`[^`]+`|\S+)",
    )
});
static HEX_REF: LazyLock<Regex> =
    LazyLock::new(|| re(&format!(r"(?i){LEAD}\b([0-9a-f]{{7,40}})\b")));
static SLASH_REF: LazyLock<Regex> =
    LazyLock::new(|| re(&format!(r"{LEAD}([\w.@-]+/[\w./@-]*[\w@-])")));
static TRAILING_PUNCT: LazyLock<Regex> = LazyLock::new(|| re(r#"[,;:.!?)\]"']+$"#));

/// "on branch x-1", "branch owner/x", "session abc-12", "head 1a2b3c4"; not
/// "branch protection", "session 2" or "head of line".
fn keyword_is_ref(prefixed: bool, keyword: &str, raw_name: &str) -> bool {
    let word = keyword.to_ascii_lowercase();
    if raw_name.starts_with('`') {
        return word != "head" && word != "commit";
    }
    let name = TRAILING_PUNCT.replace(raw_name, "");
    match word.as_str() {
        "branch" | "worktree" => {
            if prefixed {
                name.chars()
                    .any(|c| c.is_ascii_digit() || matches!(c, '/' | '\\' | '_' | '@' | '-'))
            } else {
                name.contains(['/', '\\'])
            }
        }
        "session" => {
            looks_like_ref_name(&name)
                && name.chars().any(|c| c.is_ascii_digit())
                && !name.starts_with('#')
        }
        _ => is_hex_id(&name),
    }
}

/// A reference right after one of these is the subject of a clause: "after PR
/// #12 merges" must not become "after merges".
static SUBORDINATOR: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)\b(?:after|before|when|whenever|once|since|until|till|unless|if|because|while|whether|that|which|than|as)\s*$",
    )
});

/// `text` with the matches of `regex` replaced by what `ref_text` gives (None:
/// not a reference, left alone). A reference right after a word like "after"
/// or "until" stays.
fn replace_refs(
    text: &str,
    regex: &Regex,
    ref_text: impl Fn(&Captures) -> Option<String>,
) -> String {
    regex
        .replace_all(text, |caps: &Captures| {
            let whole = caps.get(0).expect("whole match");
            let replacement = if SUBORDINATOR.is_match(&text[..whole.start()]) {
                None
            } else {
                ref_text(caps)
            };
            replacement.unwrap_or_else(|| whole.as_str().to_string())
        })
        .into_owned()
}

/// The text with every reference and its lead-in taken out. Punctuation is
/// tidied later.
fn remove_refs(text: &str) -> String {
    let out = replace_refs(text, &KEYWORD_REF, |caps| {
        let raw_name = &caps[3];
        if !keyword_is_ref(caps.get(1).is_some(), &caps[2], raw_name) {
            None
        } else if raw_name.starts_with('`') {
            Some(String::new())
        } else {
            Some(
                TRAILING_PUNCT
                    .find(raw_name)
                    .map_or("", |m| m.as_str())
                    .to_string(),
            )
        }
    });
    let out = replace_refs(&out, &LABEL_REF, |_| Some(String::new()));
    let out = replace_refs(&out, &HEX_REF, |caps| is_hex_id(&caps[1]).then(String::new));
    replace_refs(&out, &SLASH_REF, |caps| {
        let whole = caps.get(0).expect("whole match");
        let token = &caps[1];
        let prev = out[..whole.end() - token.len()].chars().next_back();
        (looks_like_branch(token) && !prev.is_some_and(|c| matches!(c, '/' | '\\' | '~')))
            .then(String::new)
    })
}

// ---- Tidying ----------------------------------------------------------------

/// Words that carry nothing alone: a clause of only these goes.
const FUNCTION_WORDS: &[&str] = &[
    "is", "was", "are", "were", "be", "been", "on", "in", "at", "to", "not", "no", "which", "that",
    "of", "the", "a", "an", "and", "or", "but", "for", "with", "by", "from", "as", "into", "see",
    "also", "then", "so", "if", "via", "than", "it", "its", "this", "there",
];

fn trim_word(word: &str) -> &str {
    word.trim_matches(|c: char| !c.is_alphanumeric())
}

/// A clause (text between , ; : marks) left with only function words after a
/// removal is dropped.
fn drop_empty_clauses(text: &str) -> String {
    fn flush(clause: &mut String, out: &mut String) {
        let words: Vec<&str> = clause
            .split_whitespace()
            .map(trim_word)
            .filter(|w| !w.is_empty())
            .collect();
        let empty = !words.is_empty()
            && words
                .iter()
                .all(|w| FUNCTION_WORDS.contains(&w.to_lowercase().as_str()));
        if !empty {
            out.push_str(clause);
        }
        clause.clear();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut clause = String::new();
    for (i, &c) in chars.iter().enumerate() {
        if matches!(c, ',' | ';' | ':') && chars.get(i + 1).is_none_or(|n| n.is_whitespace()) {
            flush(&mut clause, &mut out);
            out.push(c);
        } else {
            clause.push(c);
        }
    }
    flush(&mut clause, &mut out);
    out
}

static EMPTY_BRACKET: LazyLock<Regex> =
    LazyLock::new(|| re(r"\s*[(（][\s,;:/\x{2013}\x{2014}+&|-]*[)）]"));
static PUNCT_AFTER_OPEN: LazyLock<Regex> = LazyLock::new(|| re(r"\(\s*[,;:]\s*"));
static PUNCT_BEFORE_CLOSE: LazyLock<Regex> = LazyLock::new(|| re(r"\s*[,;:]\s*\)"));
static SPACES: LazyLock<Regex> = LazyLock::new(|| re(r"\s{2,}"));
static SPACE_BEFORE_PUNCT: LazyLock<Regex> = LazyLock::new(|| re(r"\s+([,.;:!?)])"));
static SPACE_AFTER_OPEN: LazyLock<Regex> = LazyLock::new(|| re(r"\(\s+"));
static REPEATED_PUNCT: LazyLock<Regex> = LazyLock::new(|| re(r"[,;:](?:\s*[,;:])+"));
static LEADING_CONJUNCTION: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)([:(]\s*)(?:and|or|but)\s+"));
static EDGE_PUNCT: LazyLock<Regex> = LazyLock::new(|| re(r"^[\s,;:]+|[\s,;:]+$"));
/// "… —." and "… —": a dash left right before the final mark or at the end.
static DASH_BEFORE_END: LazyLock<Regex> =
    LazyLock::new(|| re(r"\s*[\x{2013}\x{2014}-]+\s*([.!?。！？]*)$"));

/// Spacing and punctuation a removal left behind: no double spaces, " ,",
/// "( )", doubled marks, or marks at the ends. A ";" stays a ";".
fn tidy(text: &str) -> String {
    let out = EMPTY_BRACKET.replace_all(text, "");
    let out = PUNCT_AFTER_OPEN.replace_all(&out, "(");
    let out = PUNCT_BEFORE_CLOSE.replace_all(&out, ")");
    let out = SPACES.replace_all(&out, " ");
    let out = SPACE_BEFORE_PUNCT.replace_all(&out, "$1");
    let out = SPACE_AFTER_OPEN.replace_all(&out, "(");
    let out = REPEATED_PUNCT.replace_all(&out, |caps: &Captures| {
        let run = &caps[0];
        if run.contains(';') {
            ";".to_string()
        } else {
            run[..1].to_string()
        }
    });
    // "Remaining: PR 1, PR 2, and the docs" leaves "Remaining: , and the docs".
    let out = LEADING_CONJUNCTION.replace_all(&out, "$1");
    let out = EDGE_PUNCT.replace_all(&out, "");
    DASH_BEFORE_END.replace(&out, "$1").into_owned()
}

// ---- Holes ------------------------------------------------------------------

const PREPOSITIONS: &[&str] = &[
    "on", "in", "at", "to", "for", "with", "from", "by", "of", "into", "onto", "via", "about",
    "out", "against", "between", "through", "across", "upon", "under", "over", "during", "within",
    "without",
];
const ARTICLES: &[&str] = &["the", "a", "an"];
const COPULAS: &[&str] = &["is", "was", "are", "were"];
const CONJUNCTIONS: &[&str] = &["and", "or", "but"];
const CLAUSE_STARTERS: &[&str] = &[
    "which", "that", "before", "after", "because", "when", "while", "if", "so", "then",
];
/// Verbs that need an object; "opened and" with nothing between is a hole.
const OBJECT_VERBS: &[&str] = &[
    "built",
    "pushed",
    "shipped",
    "merged",
    "opened",
    "landed",
    "committed",
    "deployed",
    "released",
    "based",
    "rebased",
    "branched",
    "created",
    "closed",
    "fixed",
    "checked",
];

/// How many places in `text` read as a word that needs an object followed by
/// something that cannot be one ("on and", "the is", "for before", "is;"), or
/// a sentence or clause that starts on a word that needs something before it
/// ("is waiting", "and tests pass", "; for details"). Compared before and after cleaning: only new
/// holes count.
fn hole_count(text: &str) -> usize {
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut holes = 0;
    for (i, raw) in words.iter().enumerate() {
        let w = trim_word(raw).to_lowercase();
        let punct_after = raw.ends_with([',', ';', ':', ')']);
        let next = words.get(i + 1).map(|n| trim_word(n).to_lowercase());
        let next_is = |list: &[&str]| next.as_deref().is_some_and(|n| list.contains(&n));
        let is_prep = PREPOSITIONS.contains(&w.as_str());
        let is_article = ARTICLES.contains(&w.as_str());
        let is_copula = COPULAS.contains(&w.as_str());
        holes += usize::from(
            (is_prep || is_article)
                && (punct_after
                    || next.is_none()
                    || next_is(PREPOSITIONS)
                    || next_is(CONJUNCTIONS)
                    || next_is(CLAUSE_STARTERS)
                    || next_is(COPULAS))
                || (is_copula
                    && (i == 0 || punct_after || next.is_none() || next_is(CONJUNCTIONS)))
                || ((i == 0 || words[i - 1].ends_with(';'))
                    && (is_prep
                        || CONJUNCTIONS.contains(&w.as_str())
                        || w == "which"
                        || w == "that"))
                || (OBJECT_VERBS.contains(&w.as_str())
                    && (next_is(CONJUNCTIONS) || next_is(&["for"]))),
        );
    }
    holes
}

// ---- Sentences --------------------------------------------------------------

/// A sentence body, its end mark, and the space after it. A line ends a
/// sentence too, and stays a line: AI tools often write a summary as lines or
/// bullets, and run together they read as one broken sentence (UX-SPACE-1).
fn sentences(text: &str) -> Vec<(String, String, String)> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut body = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        let abbreviation = {
            let lower = body.to_lowercase();
            // A number that opens a line is a list mark, not a sentence.
            let list_number =
                !body.trim().is_empty() && body.trim().chars().all(|c| c.is_ascii_digit());
            list_number
                || lower.ends_with("e.g")
                || lower.ends_with("i.e")
                || lower.ends_with(" vs")
        };
        let ends = matches!(c, '。' | '！' | '？')
            || c == '\n'
            || (matches!(c, '.' | '!' | '?')
                && next.is_none_or(char::is_whitespace)
                && !(c == '.' && abbreviation));
        if !ends {
            body.push(c);
            i += 1;
            continue;
        }
        let mut term = String::new();
        if c != '\n' {
            term.push(c);
        }
        i += 1;
        // "！！" and "。」" end one sentence, not two.
        while matches!(c, '。' | '！' | '？')
            && chars
                .get(i)
                .is_some_and(|c| "。！？」』”’）)】》".contains(*c))
        {
            term.push(chars[i]);
            i += 1;
        }
        let mut after = String::new();
        let mut line_ends = c == '\n';
        while i < chars.len() && chars[i].is_whitespace() {
            line_ends |= chars[i] == '\n';
            after.push(chars[i]);
            i += 1;
        }
        if line_ends {
            after = "\n".to_string();
        }
        out.push((std::mem::take(&mut body), term, after));
    }
    if !body.trim().is_empty() {
        out.push((body, String::new(), String::new()));
    }
    out
}

static CJK_BRACKET: LazyLock<Regex> = LazyLock::new(|| re(r"\s*[(（]([^()（）]*)[)）]"));
static CJK_LABEL_START: LazyLock<Regex> =
    LazyLock::new(|| re(&format!(r"^\s*{}\s*[:：,，]?\s*", label_run())));
static CJK_LABEL_END: LazyLock<Regex> =
    LazyLock::new(|| re(&format!(r"\s*[:：,，]?\s*{}\s*$", label_run())));
static LETTER_LABEL: LazyLock<Regex> = LazyLock::new(|| re(r"\bPR\s+[A-Z]\b"));
static LETTER_WORD: LazyLock<Regex> = LazyLock::new(|| re(r"\b[A-HJ-Z]\b"));
static LETTER_OR_DIGIT: LazyLock<Regex> = LazyLock::new(|| re(r"[\p{L}\p{N}]"));
static UUID: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)[ \t]?\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b")
});

/// In a sentence with CJK text: only a bracket holding nothing but
/// references, and a label run at the very start or end.
fn clean_cjk(body: &str) -> String {
    // Two labels in one sentence ("PR 12和PR 13") leave a join word behind:
    // kept as written.
    let single = LABEL_RUN.find_iter(body).count() == 1;
    let out = CJK_BRACKET.replace_all(body, |caps: &Captures| {
        if LETTER_OR_DIGIT.is_match(&remove_refs(&caps[1])) {
            caps[0].to_string()
        } else {
            String::new()
        }
    });
    let out = if single {
        let start_gone = CJK_LABEL_START.replace(&out, "").into_owned();
        CJK_LABEL_END.replace(&start_gone, "").into_owned()
    } else {
        out.into_owned()
    };
    if out == body {
        body.to_string()
    } else {
        tidy(&out)
    }
}

static LIST_AFTER: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^\s*(?:,\s*)?(?:and|&|\+)\s+(\S+)"));
static LIST_BEFORE: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\S\s*(?:,\s*)?(?:and|&|\+)\s+$"));

/// A label run joined by "and" or "&" to other content: one item of a list,
/// so the sentence stays.
fn label_is_list_item(body: &str) -> bool {
    LABEL_RUN
        .find_iter(body)
        .any(|m| list_after(&body[m.end()..]) || LIST_BEFORE.is_match(&body[..m.start()]))
}

/// "and"/"&" then another item; "and pinged the reviewer" (a word ending in
/// "ed") is a second action, not a list item.
fn list_after(rest: &str) -> bool {
    LIST_AFTER.captures(rest).is_some_and(|c| {
        let word = &c[1];
        let letters: String = word
            .chars()
            .take_while(|c| c.is_ascii_alphabetic())
            .collect();
        let boundary = word[letters.len()..]
            .chars()
            .next()
            .is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
        let verb = boundary && letters.len() > 2 && letters.to_ascii_lowercase().ends_with("ed");
        !verb
    })
}

/// A clause (sentence start, after ";" or ":", or inside "(") whose first word went and
/// now starts in lowercase has lost its subject.
fn lost_subject(body: &str) -> bool {
    let mut clauses = Vec::new();
    let mut start = 0;
    let bytes: Vec<(usize, char)> = body.char_indices().collect();
    for (k, &(i, c)) in bytes.iter().enumerate() {
        let at_break =
            matches!(c, ';' | ':') && bytes.get(k + 1).is_some_and(|n| n.1.is_whitespace());
        if at_break || c == '(' {
            clauses.push(&body[start..i + 1]);
            start = i + 1;
        }
    }
    clauses.push(&body[start..]);
    clauses.into_iter().any(|clause| {
        let clause = clause.trim();
        let original = trim_word(clause.split_whitespace().next().unwrap_or(""));
        let cleaned = tidy(&drop_empty_clauses(&remove_refs(clause)));
        let first = trim_word(cleaned.split_whitespace().next().unwrap_or(""));
        let letter = first.chars().next();
        !cleaned.is_empty()
            && first != original
            && letter.is_some_and(|c| c.to_uppercase().next() != Some(c))
    })
}

fn clean_sentence(body: &str) -> String {
    let body = body.trim();
    let original = shorten_paths(body);
    if body.chars().any(is_cjk) {
        let cleaned = shorten_paths(&clean_cjk(body));
        return if cleaned.trim().is_empty() {
            original
        } else {
            cleaned
        };
    }
    let removed = remove_refs(body);
    if removed == body {
        return original;
    }
    let cleaned = shorten_paths(&tidy(&drop_empty_clauses(&removed)));
    // Cleaning that would leave nothing keeps the line as written.
    if cleaned.trim().is_empty() {
        return original;
    }
    // A line that would now open on a bracket has lost what the bracket was about.
    if cleaned.trim_start().starts_with('(') && !body.starts_with('(') {
        return original;
    }
    // "merge A first" means nothing once "PR A" is gone: the sentence stays.
    if LETTER_LABEL.is_match(body) && LETTER_WORD.is_match(&LABEL_RUN.replace_all(body, "")) {
        return original;
    }
    // A clause that lost its subject, or one item of a list: the sentence stays.
    if lost_subject(body) || label_is_list_item(body) {
        return original;
    }
    // The writer's own holes do not count, and a label like "PR A" is not an article.
    if hole_count(&cleaned) > hole_count(&LABEL_RUN.replace_all(body, "REF")) {
        original
    } else {
        cleaned
    }
}

/// A Brief line as a person reads it: references taken out with the small
/// lead-in that pointed at them, paths shortened to their last part.
pub fn clean(text: &str) -> String {
    clean_sentences(text, usize::MAX)
}

/// Where the work stands, until the night writes it in plain words
/// (UX-SPACE-1): the first two sentences of the AI's summary, cleaned.
pub fn plain_summary(text: &str) -> String {
    clean_sentences(text, 2)
}

/// The marks that make a line a heading.
static HEADING: LazyLock<Regex> = LazyLock::new(|| re(r"^#{1,6}\s+"));

/// The first `count` sentences of `text`, cleaned.
fn clean_sentences(text: &str, count: usize) -> String {
    let text = UUID.replace_all(text, "").into_owned();
    let mut out = String::new();
    let mut kept = 0;
    for (body, term, after) in sentences(&text) {
        if kept == count {
            break;
        }
        // A heading keeps its words, not its marks, and is no sentence.
        let named = HEADING.replace(&body, "");
        let cleaned = clean_sentence(&named);
        if cleaned.trim().is_empty() {
            continue;
        }
        if body.chars().any(char::is_alphanumeric) && named.len() == body.len() {
            kept += 1;
        }
        out.push_str(&cleaned);
        out.push_str(&term);
        if after.is_empty() && !term.is_empty() && !term.starts_with(['。', '！', '？']) {
            out.push(' ');
        }
        out.push_str(&after);
    }
    out.trim().to_string()
}

/// The first sentence of `text`, cleaned, cut at a word boundary to `max`
/// characters with an ellipsis. Cleaning comes first so an id is never half
/// kept by the cut.
pub fn plain_fallback(text: &str, max: usize) -> String {
    // A heading only names what follows, and one line has room for one thing.
    let under: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim().is_empty() && !HEADING.is_match(line.trim_start()))
        .collect();
    let under = under.join("\n");
    let sentence = clean_sentences(if under.is_empty() { text } else { &under }, 1);
    let sentence = sentence.as_str();
    if sentence.chars().count() <= max {
        return sentence.to_string();
    }
    let cut: String = sentence.chars().take(max).collect();
    let cut = match cut.rfind(char::is_whitespace) {
        Some(i) if cut[..i].chars().count() > max / 2 => &cut[..i],
        _ => cut.as_str(),
    };
    format!("{}…", trim_dangling(cut))
}

/// Words a cut line must not end on: they promise a word that was cut away.
const DANGLING: &[&str] = &[
    "pr", "prs", "issue", "the", "a", "an", "of", "in", "on", "at", "to", "for", "with", "and",
    "or", "via", "see", "from", "by",
];

/// After a cut: drop trailing punctuation, open brackets and dangling words.
/// Keep in step with `cutAtWord` in briefText.ts.
fn trim_dangling(cut: &str) -> &str {
    let mut s = cut;
    loop {
        s = s.trim_end_matches([' ', ',', ';', ':', '.', '-', '(', '[', '{', '（']);
        let start = s
            .char_indices()
            .rev()
            .find(|(_, c)| c.is_whitespace())
            .map_or(0, |(i, c)| i + c.len_utf8());
        let word = &s[start..];
        if start > 0 && DANGLING.contains(&word.to_lowercase().as_str()) {
            s = &s[..start];
        } else {
            return s;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_ids(text: &str) {
        for bad in [
            "#1", "16e2", "branch", "worktree", "~/", "claude/", "wt-", "()", "( ", " ,",
        ] {
            assert!(!text.contains(bad), "{bad:?} left in {text:?}");
        }
    }

    /// UX-SPACE-1: where the work stands is a sentence or two.
    #[test]
    fn ux_space_1_a_summary_keeps_its_first_two_sentences() {
        for (summary, shown) in [
            (
                "Trust fixes merged (#1236). Signing, e.g. on Windows, waits. Next is the docs.",
                "Trust fixes merged. Signing, e.g. on Windows, waits.",
            ),
            (
                "修正都合併了。Windows 簽章還沒好！接下來寫文件。",
                "修正都合併了。Windows 簽章還沒好！",
            ),
            ("One sentence only.", "One sentence only."),
            ("修好了！！\n下一步\n再下一步", "修好了！！\n下一步"),
            ("Fixed x\nDone y\n```\ncargo test", "Fixed x\nDone y"),
            (
                "他說「停。」\n然後我們停了。\n接著回家。",
                "他說「停。」\n然後我們停了。",
            ),
            // Written as lines or bullets: every line stays a line.
            (
                "Starter is lively\nRye loaves still come out dense\nNext is a longer proof",
                "Starter is lively\nRye loaves still come out dense",
            ),
            (
                "## Done\n\n- Starter is lively\n## Not done\n- Rye is dense\n- Oven",
                "Done\n- Starter is lively\nNot done\n- Rye is dense",
            ),
            (
                "1. Water the bed\n2. Compare rye vs. wheat\n3. Weed",
                "1. Water the bed\n2. Compare rye vs. wheat",
            ),
            ("", ""),
        ] {
            assert_eq!(plain_summary(summary), shown);
        }
    }

    /// Shared with app/ui/components/memory/space-detail/briefText.test.ts: both
    /// sides must give the same text for every line.
    #[test]
    fn shared_fixture_lines_read_the_same_as_the_web_copy() {
        let cases: Vec<(String, String)> = serde_json::from_str(include_str!(
            "../../../app/ui/components/memory/space-detail/briefText.fixtures.json"
        ))
        .expect("fixture list");
        let wrong: Vec<String> = cases
            .iter()
            .filter(|(raw, want)| clean(raw) != *want)
            .map(|(raw, want)| format!("{raw:?} -> {:?} (want {want:?})", clean(raw)))
            .collect();
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn real_hand_off_shapes_read_cleanly() {
        let a = plain_fallback(
            "PR #1569 (7xuanlu/low-disk-stop, head 16e25880), 2026-12-09.",
            80,
        );
        no_ids(&a);
        assert_eq!(a, "2026-12-09.");
        let b = plain_fallback(
            "PR #1444 (branch claude/import-only, worktree ~/Repos/wt-import-only): import flow split",
            80,
        );
        no_ids(&b);
        assert_eq!(b, "import flow split");
        let c = plain_fallback(
            "in progress: rename sweep across crates, worktree ~/Repos/wenlan-rename-sweep-1209 holds the WIP",
            80,
        );
        no_ids(&c);
        assert!(
            c.starts_with("in progress: rename sweep across crates"),
            "{c}"
        );
        assert!(!c.contains("1209"), "{c}");
    }

    #[test]
    fn prose_stays_and_a_reference_goes_with_its_lead_in_only() {
        for keep in [
            "Check which branch this was based on.",
            "The folder it was created in, then more",
            "Look at on-call rotation first",
        ] {
            assert_eq!(clean(keep), keep);
        }
        assert_eq!(clean("Tiles built on claude/tile-states"), "Tiles");
        assert_eq!(
            clean("Work (built on claude/rules-tiles /) done"),
            "Work done"
        );
        assert_eq!(
            clean("Fix pushed on claude/rules-tiles today"),
            "Fix pushed today"
        );
        assert_eq!(
            clean("Rules shipped in 1a2b3c4d5, tests pass"),
            "Rules shipped, tests pass"
        );
        assert_eq!(
            clean("It was pushed at a1b2c3d4 on main"),
            "It was pushed on main"
        );
        assert_eq!(
            clean("Works when built on macOS/Windows"),
            "Works when built on macOS/Windows"
        );
    }

    #[test]
    fn names_with_a_keyword_or_without_go_and_plain_words_stay() {
        assert_eq!(
            clean("Pushed on branch claude/space-x today."),
            "Pushed today."
        );
        assert_eq!(clean("Fix (see 9f3a2b1c0d) now"), "Fix now");
        assert_eq!(
            clean("Keep the branch up-to-date."),
            "Keep the branch up-to-date."
        );
        assert_eq!(clean("A defaced page"), "A defaced page");
        assert_eq!(clean("Closed issue #77 and PR #12."), "Closed.");
        assert_eq!(
            clean("Session 0b1c2d3e-0000-4000-8000-123456789abc ended"),
            "Session ended"
        );
    }

    #[test]
    fn a_sentence_with_a_hole_is_kept_as_written() {
        for keep in [
            "Merged abc1234 and head deadbeef1, see #1444.",
            "PR B (#1588) is waiting on PR A.",
            "Work is on claude/foo-bar and needs a rebase.",
            "Both PR A and PR B are green; merge A first.",
            "After PR 1590 merges, turn the flag on.",
            "合并了 PR #1590，然后发布。",
            "已合并PR 12和PR 13。",
        ] {
            assert_eq!(clean(keep), keep);
        }
    }

    #[test]
    fn a_clause_goes_only_when_nothing_but_function_words_is_left() {
        assert_eq!(clean("Merged PR #12, then PR #13, done."), "Merged, done.");
        // One item of a list, or a clause left without its subject: as written.
        for keep in [
            "Remaining: PR 12, PR 13, and the docs page.",
            "PR #12 merged; turn it on.",
        ] {
            assert_eq!(clean(keep), keep);
        }
    }

    #[test]
    fn bracketed_prose_stays() {
        for text in [
            "Works on (macOS/Windows) now",
            "Needs (read/write) access",
            "Fix (and/or) logic",
            "Fix the (head of line) block",
            "Turn on (branch protection) today",
            "Saved (session notes) for later",
            "Talked in session 2 about it",
        ] {
            assert_eq!(clean(text), text, "{text}");
        }
        assert_eq!(clean("Done (7xuanlu/low-disk-stop, head 16e25880)"), "Done");
    }

    #[test]
    fn cuts_at_a_word_boundary_after_cleaning() {
        let text = "Rework the importer so folders and single files share one reading path (PR #1444, 16e25880) before shipping";
        let line = plain_fallback(text, 60);
        assert!(line.ends_with('…') && !line.contains("PR"), "{line}");
        assert!(line.chars().count() <= 61);
        assert_eq!(plain_fallback("One thing. Two things.", 80), "One thing.");
        for (item, shown) in [
            ("## Summary\nFixed the login bug.", "Fixed the login bug."),
            ("## Blocked", "Blocked"),
            ("1. Fix the login. Then rest.", "1. Fix the login."),
            ("Compare rye vs. wheat\nThen bake", "Compare rye vs. wheat"),
            ("他說「停。」\n然後我們停了。", "他說「停。」"),
        ] {
            assert_eq!(plain_fallback(item, 80), shown);
        }
    }

    #[test]
    fn a_cut_never_ends_on_a_dangling_word_or_open_bracket() {
        // Keep in step with briefText.test.ts.
        assert_eq!(
            plain_fallback(
                "Quick note Weekly retro step 1 and the follow-up review of the open work for this cycle today",
                80
            ),
            "Quick note Weekly retro step 1 and the follow-up review of the open work…"
        );
        assert_eq!(
            trim_dangling("Weekly retro step 1 (record when the"),
            "Weekly retro step 1 (record when"
        );
        assert_eq!(trim_dangling("Retro step 1 ("), "Retro step 1");
    }

    #[test]
    fn the_cut_handles_wide_spaces() {
        let long = format!("{}\u{3000}问题 and more words here", "修复".repeat(45));
        let _ = plain_fallback(&long, 80);
        let nbsp = format!("{} fixed\u{a0}in", "word ".repeat(20));
        let _ = plain_fallback(&nbsp, 80);
        assert_eq!(trim_dangling("修复\u{3000}问题 and"), "修复\u{3000}问题");
    }
}
