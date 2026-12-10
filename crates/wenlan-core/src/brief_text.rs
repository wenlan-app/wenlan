// SPDX-License-Identifier: Apache-2.0
//! A Brief item as a person reads it when the night has not written its plain
//! line yet (UX-SPACE-2): the AI's own words with PR and issue numbers, commit
//! ids, branch and worktree names, paths and session ids taken out, then cut
//! to a short first sentence. Display only: the Brief text itself, and what an
//! AI tool reads, are never changed.

use regex::{Captures, Regex};
use std::sync::LazyLock;

/// `\b` and `\w` are ASCII here, as in the web copy (briefText.ts): a reference
/// next to CJK text is then seen the same way by both.
fn re(pattern: &str) -> Regex {
    let pattern = pattern
        .replace(r"\b", r"(?-u:\b)")
        .replace(r"\w", "a-zA-Z0-9_");
    Regex::new(&pattern).expect("brief text pattern")
}

static UUID: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b"));
static PAREN: LazyLock<Regex> = LazyLock::new(|| re(r"\(([^()]*)\)"));
static PART_KEYWORD: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)^(?:on\s+|in\s+)?(?:branch|worktree|session|head|commit)[:\s]+(\S+)")
});
static PART_SLASH_NAME: LazyLock<Regex> = LazyLock::new(|| re(r"^[\w.@-]+/[\w./@-]+$"));
static PART_PATH: LazyLock<Regex> = LazyLock::new(|| re(r"^(?:~|[A-Za-z]:)?[\\/]"));
static PATH: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)(^|[\s(])(?:(?:on\s+|in\s+)?(?:the\s+)?(?:branch|worktree|session)[:\s]+)?(?:~|[A-Za-z]:)?(?:[\\/][^\s,;)\]]+)+[\\/]?",
    )
});
static KEYWORD_NAME: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)\s*\b((?:on|in)\s+)?(?:the\s+)?(?:branch|worktree)[:\s]+(?:`[^`]+`|([\w.@/-]*[\w@-]))")
});
static SESSION_NAME: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\s*\bsession[:\s]+(?:`[^`]+`|([\w.@-]*\d[\w.@-]*))"));
static PUNCT_AFTER_OPEN: LazyLock<Regex> = LazyLock::new(|| re(r"\(\s*[,;]\s*"));
static PUNCT_BEFORE_CLOSE: LazyLock<Regex> = LazyLock::new(|| re(r"\s*[,;]\s*\)"));
static SPACE_BEFORE_PUNCT: LazyLock<Regex> = LazyLock::new(|| re(r"\s+([,.;:)])"));
static REPEATED_PUNCT: LazyLock<Regex> = LazyLock::new(|| re(r"([,;])(?:\s*[,;])+"));
static COMMA_BEFORE_STOP: LazyLock<Regex> = LazyLock::new(|| re(r"[,;]+([.!?])"));
static LEADING_PUNCT: LazyLock<Regex> = LazyLock::new(|| re(r"^[\s,;:.-]+"));
static TRAILING_PUNCT: LazyLock<Regex> = LazyLock::new(|| re(r"[\s,;:]+$"));
static HEX: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\b(?:(?:at|in|on|to)\s+)?(?:(?:head|commit)\s+)?[0-9a-f]{7,40}\b"));
static PR_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\b(?:PRs?|pull\s+requests?|issues?)\s*#\d+|#\d{2,}\b"));
const VERBS: &str = "built|pushed|shipped|merged|opened|landed|committed|deployed|released|based|rebased|branched|created";
/// "built on claude/tile-states", with the " /" an earlier cut may leave.
static VERB_REF: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r"(?i)\s*\b(?:{VERBS})\s+(?:on|in|to|from)\s+([\w.@-]+/[\w./@-]*[\w@-])(?:\s+/)?"
    ))
});
/// "shipped in –," or "opened: at," once the id after the preposition is gone.
static VERB_DANGLING: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r"(?i)\s*\b(?:{VERBS})(?:\s+(?:at|in|on|to)\s*[\u2013\u2014-]|:\s*(?:(?:at|in|on|to)\b)?)\s*([,;.)])"
    ))
});
static EMPTY_PAREN: LazyLock<Regex> = LazyLock::new(|| re(r"\(\s*[,;:]*\s*\)"));

fn is_cjk(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}')
}

/// Whether the nearest non-space character on either side of a match is CJK.
/// A reference inside CJK text is left as written: taking it out would leave
/// "在里修好了" and no rule of ours can mend that sentence.
fn touches_cjk(text: &str, start: usize, end: usize) -> bool {
    text[..start]
        .chars()
        .rev()
        .find(|c| !c.is_whitespace())
        .is_some_and(is_cjk)
        || text[end..]
            .chars()
            .find(|c| !c.is_whitespace())
            .is_some_and(is_cjk)
}

/// `re`'s matches taken out of `text`, except those that touch CJK text.
fn drop_unless_cjk(re: &Regex, text: &str) -> String {
    re.replace_all(text, |caps: &Captures| {
        let m = caps.get(0).expect("whole match");
        if touches_cjk(text, m.start(), m.end()) {
            m.as_str().to_string()
        } else {
            String::new()
        }
    })
    .into_owned()
}

fn is_hex_id(token: &str) -> bool {
    (7..=40).contains(&token.len())
        && token.chars().all(|c| c.is_ascii_hexdigit())
        && token.chars().any(|c| c.is_ascii_digit())
        && token.chars().any(|c| c.is_ascii_alphabetic())
}

/// A branch or worktree name that looks like an id rather than a word.
fn looks_like_name(name: &str) -> bool {
    name.chars()
        .any(|c| c.is_ascii_digit() || matches!(c, '/' | '_' | '-' | '@'))
}

/// A keyword's name that is a reference, not a word or a bare number.
fn looks_like_ref_name(name: &str) -> bool {
    !name.chars().all(|c| c.is_ascii_digit())
        && name
            .chars()
            .any(|c| c.is_ascii_digit() || matches!(c, '/' | '-' | '_'))
}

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

fn is_id_part(part: &str) -> bool {
    let part = part.trim();
    PART_KEYWORD
        .captures(part)
        .is_some_and(|caps| looks_like_ref_name(&caps[1]))
        || PART_PATH.is_match(part)
        || looks_like_slash_ref(part)
        || is_hex_id(part)
        || part.starts_with('#')
}

/// The text with the ids a person never needs taken out. A clause that holds
/// a code reference is dropped whole (see `clauses`), then single ids that
/// are left are taken out word by word.
pub fn clean(text: &str) -> String {
    let text = UUID.replace_all(text, "").into_owned();
    let mut out = String::new();
    for (body, term, after) in sentences(&text) {
        let mut cleaned = strip_ids(&sentence_clauses(&body));
        // Taking a reference out must not leave a hole ("on and", "the is"):
        // a line kept as written beats a broken one.
        if hole_count(&cleaned) > hole_count(&body) {
            cleaned = body.trim().to_string();
        }
        if cleaned.trim().is_empty() {
            continue;
        }
        out.push_str(&cleaned);
        out.push_str(&term);
        if after.is_empty() && !term.is_empty() && !matches!(term.as_str(), "。" | "！" | "？") {
            out.push(' ');
        }
        out.push_str(&after);
    }
    out.trim().to_string()
}

fn strip_ids(text: &str) -> String {
    let mut out = UUID.replace_all(text, "").into_owned();
    out = VERB_REF
        .replace_all(&out, |caps: &Captures| {
            let name = &caps[1];
            if name.to_ascii_lowercase().starts_with("claude/") || looks_like_slash_ref(name) {
                String::new()
            } else {
                caps[0].to_string()
            }
        })
        .into_owned();
    out = PAREN
        .replace_all(&out, |caps: &Captures| {
            let kept: Vec<&str> = caps[1]
                .split(',')
                .filter(|part| !part.trim().is_empty() && !is_id_part(part))
                .collect();
            if kept.is_empty() {
                String::new()
            } else {
                format!("({})", kept.join(",").trim())
            }
        })
        .into_owned();
    out = PATH.replace_all(&out, "$1").into_owned();
    out = KEYWORD_NAME
        .replace_all(&out, |caps: &Captures| match caps.get(2) {
            // "on branch x-1" is a name; a bare "branch x" only with a "/".
            Some(name) => {
                let is_name = if caps.get(1).is_some() {
                    looks_like_name(name.as_str())
                } else {
                    name.as_str().contains('/')
                };
                if is_name {
                    String::new()
                } else {
                    caps[0].to_string()
                }
            }
            None => String::new(),
        })
        .into_owned();
    out = SESSION_NAME
        .replace_all(&out, |caps: &Captures| match caps.get(1) {
            // "session 2" is prose; "session abc-12" is an id.
            Some(name) if !looks_like_ref_name(name.as_str()) => caps[0].to_string(),
            _ => String::new(),
        })
        .into_owned();
    out = HEX
        .replace_all(&out, |caps: &Captures| {
            let word = caps[0].split_whitespace().last().unwrap_or("");
            if is_hex_id(word) {
                String::new()
            } else {
                caps[0].to_string()
            }
        })
        .into_owned();
    out = drop_unless_cjk(&PR_NUMBER, &out);
    out = EMPTY_PAREN.replace_all(&out, "").into_owned();
    out = VERB_DANGLING.replace_all(&out, "$1").into_owned();
    // Punctuation the removals left behind.
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let out = PUNCT_AFTER_OPEN.replace_all(&out, "(");
    let out = PUNCT_BEFORE_CLOSE.replace_all(&out, ")");
    let out = SPACE_BEFORE_PUNCT.replace_all(&out, "$1");
    let out = REPEATED_PUNCT.replace_all(&out, "$1");
    let out = COMMA_BEFORE_STOP.replace_all(&out, "$1");
    let out = LEADING_PUNCT.replace_all(&out, "");
    let out = TRAILING_PUNCT.replace_all(&out, "");
    out.into_owned()
}

// ---- Clause level cleaning -------------------------------------------------
// Keep in step with `clauses` in src/components/memory/space-detail/briefText.ts.

/// A reference label always carries its number: "PR #12", "PR 12", "PR B",
/// "PRs 12 and 13" (the whole run), "issue #5", "#1588". A bare "PR" is a word
/// and is never a reference.
static LABEL_REF: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"\bPRs?\s*#?\d+(?:\s*(?:,|and|&)\s*#?\d+)*\b|\bPR\s*[A-Z]\b|\b(?:[Ii]ssues?|[Pp]ull\s+[Rr]equests?)\s*#\d+|#\d{2,}\b",
    )
});
static NON_SPACE: LazyLock<Regex> = LazyLock::new(|| re(r"\S+"));
static KEYWORD_REF: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)\b((?:on\s+|in\s+)?)(branch|worktree|session|head|commit)[:\s]+(?:(`)[^`]+`|(\S+))")
});
static SLASH_TOKEN: LazyLock<Regex> = LazyLock::new(|| re(r"[\w.@-]+/[\w./@-]*[\w@-]"));
static BARE_NUMBER_REF: LazyLock<Regex> = LazyLock::new(|| re(r"#\d+\b"));

/// Words a sentence cannot end on, and a clause made only of them says nothing.
const DANGLING: &[&str] = &[
    "is", "was", "are", "were", "be", "been", "on", "in", "at", "to", "not", "no", "which", "that",
    "of", "the", "a", "an", "and", "or", "but", "for", "with", "by", "from", "as", "into", "see",
    "also", "then", "so", "if", "via", "than", "it", "its", "this", "there",
];

fn trim_word(word: &str) -> &str {
    word.trim_matches(|c: char| !c.is_alphanumeric())
}

fn is_dangling_word(word: &str) -> bool {
    let w = trim_word(word).to_lowercase();
    !w.is_empty() && DANGLING.contains(&w.as_str())
}

/// A keyword and the name after it that is a reference: "on branch x-1",
/// "branch owner/x", "session abc-12", "head 1a2b3c4"; not "branch protection",
/// "session 2" or "head of line".
fn keyword_is_ref(caps: &Captures) -> bool {
    let keyword = caps[2].to_ascii_lowercase();
    if caps.get(3).is_some() {
        return keyword != "head" && keyword != "commit";
    }
    let name = caps
        .get(4)
        .map(|m| m.as_str().trim_matches(|c: char| ",;:.!?()".contains(c)))
        .unwrap_or("");
    match keyword.as_str() {
        "branch" | "worktree" => {
            if caps[1].is_empty() {
                name.contains('/')
            } else {
                looks_like_name(name)
            }
        }
        "session" => {
            looks_like_ref_name(name)
                && name.chars().any(|c| c.is_ascii_digit())
                && !name.starts_with('#')
        }
        _ => is_hex_id(name),
    }
}

const TOKEN_PUNCT: &str = ",;:.!?()[]\"'";

/// Where a clause holds a reference: a PR or issue label, a number reference,
/// a branch, worktree or session name, or an owner/name reference.
fn ref_spans(clause: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    for m in LABEL_REF.find_iter(clause) {
        if !touches_cjk(clause, m.start(), m.end()) {
            spans.push((m.start(), m.end()));
        }
    }
    for caps in KEYWORD_REF.captures_iter(clause) {
        let m = caps.get(0).expect("whole match");
        if keyword_is_ref(&caps) && !touches_cjk(clause, m.start(), m.end()) {
            spans.push((m.start(), m.end()));
        }
    }
    for m in NON_SPACE.find_iter(clause) {
        let token = m.as_str();
        let trimmed = token.trim_matches(|c: char| TOKEN_PUNCT.contains(c));
        if looks_like_branch(trimmed) {
            let lead = token.len()
                - token
                    .trim_start_matches(|c: char| TOKEN_PUNCT.contains(c))
                    .len();
            spans.push((m.start() + lead, m.start() + lead + trimmed.len()));
        }
    }
    spans
}

fn has_code_ref(clause: &str) -> bool {
    !ref_spans(clause).is_empty()
}

/// What a clause that ends in its references still says: "Merged PR #12" is
/// "Merged". None when a reference leads or sits mid-clause, or nothing
/// readable is left.
fn tail_remainder(clause: &str) -> Option<String> {
    let spans = ref_spans(clause);
    let first = spans.iter().map(|s| s.0).min()?;
    let last = spans.iter().map(|s| s.1).max()?;
    if clause[last..].chars().any(char::is_alphanumeric) {
        return None;
    }
    // A prefix that ends on "on" or "for" lost its object with the reference.
    let prefix = clause[..first]
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let kept = trim_dangling(&prefix, true);
    if kept == prefix && kept.chars().any(char::is_alphanumeric) {
        Some(kept)
    } else {
        None
    }
}

/// A branch name: "claude/x", or "owner/name" with a digit, "-" or "_"; never
/// a file path or a URL.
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
    // A known prefix ("fix/x") is a branch whatever follows; otherwise a slash
    // word is a branch only with a stronger signal: a digit together with a
    // "-" or "_" ("7xuanlu/low-disk-stop").
    let first = token.split('/').next().unwrap_or("").to_ascii_lowercase();
    BRANCH_PREFIXES.contains(&first.as_str())
        || (looks_like_slash_ref(token)
            && token.chars().any(|c| c.is_ascii_digit())
            && token.chars().any(|c| matches!(c, '-' | '_')))
}

/// The text with every reference taken out of it, word by word. Used when a
/// whole sentence is references.
fn strip_refs(text: &str) -> String {
    let mut out = drop_unless_cjk(&LABEL_REF, &strip_ids(text));
    out = drop_unless_cjk(&BARE_NUMBER_REF, &out);
    let before = out.clone();
    out = KEYWORD_REF
        .replace_all(&before, |caps: &Captures| {
            let m = caps.get(0).expect("whole match");
            let is_ref = keyword_is_ref(caps) && !touches_cjk(&before, m.start(), m.end());
            if is_ref {
                String::new()
            } else {
                caps[0].to_string()
            }
        })
        .into_owned();
    out = SLASH_TOKEN
        .replace_all(&out, |caps: &Captures| {
            let token = &caps[0];
            if looks_like_branch(token) {
                String::new()
            } else {
                token.to_string()
            }
        })
        .into_owned();
    strip_ids(&out)
}

struct Clause {
    /// The delimiters between the clause before and this one.
    lead: String,
    text: String,
}

/// A sentence body, its end mark, and the space after it.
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
            lower.ends_with("e.g") || lower.ends_with("i.e")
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
        let mut after = String::new();
        while i < chars.len() && chars[i].is_whitespace() {
            after.push(chars[i]);
            i += 1;
        }
        out.push((std::mem::take(&mut body), term, after));
    }
    if !body.trim().is_empty() {
        out.push((body, String::new(), String::new()));
    }
    out
}

fn split_clauses(body: &str) -> (Vec<Clause>, String) {
    let chars: Vec<char> = body.chars().collect();
    let mut clauses = Vec::new();
    let mut lead = String::new();
    let mut text = String::new();
    for (i, &c) in chars.iter().enumerate() {
        let next = chars.get(i + 1).copied();
        let delimiter = matches!(c, '(' | ')' | '（' | '）' | '，' | '；' | '：' | '–' | '—')
            || (matches!(c, ',' | ';' | ':') && next.is_none_or(char::is_whitespace));
        if !delimiter {
            text.push(c);
            continue;
        }
        if text.trim().is_empty() {
            text.clear();
        } else {
            clauses.push(Clause {
                lead: std::mem::take(&mut lead),
                text: text.trim().to_string(),
            });
            text.clear();
        }
        lead.push(match c {
            '（' => '(',
            '）' => ')',
            '，' => ',',
            '；' => ';',
            '：' => ':',
            '–' | '—' => ',',
            other => other,
        });
    }
    if !text.trim().is_empty() {
        clauses.push(Clause {
            lead: std::mem::take(&mut lead),
            text: text.trim().to_string(),
        });
    }
    (clauses, lead)
}

/// A kept clause for the output. A clause of only dangling words says nothing
/// and goes. With `trim_end` (the clause sits right before a dropped one, or
/// the text was already changed) it also loses the words it cannot end on;
/// otherwise it is real prose and stays as written.
fn trim_dangling(clause: &str, trim_end: bool) -> String {
    let mut words: Vec<&str> = clause.split_whitespace().collect();
    if words.iter().all(|w| is_dangling_word(w)) {
        return String::new();
    }
    while trim_end && words.last().is_some_and(|w| is_dangling_word(w)) {
        words.pop();
    }
    while words.first().is_some_and(|w| {
        matches!(
            trim_word(w).to_lowercase().as_str(),
            "and" | "or" | "but" | "so"
        )
    }) && words.len() > 1
    {
        words.remove(0);
    }
    words.join(" ")
}

fn render_lead(lead: &str, open: &mut usize) -> String {
    let mut out = String::new();
    for c in lead.chars() {
        match c {
            '(' => {
                *open += 1;
                out.push_str(" (");
            }
            ')' if *open > 0 => {
                *open -= 1;
                out.push_str(") ");
            }
            ')' => {}
            other => {
                out.push(other);
                out.push(' ');
            }
        }
    }
    out
}

/// One sentence's clauses with the ones holding a code reference dropped and
/// the rest joined with natural punctuation. `None` when no clause holds one.
/// With `trim_all` (the text was already changed by `strip_refs`) every kept
/// clause is trimmed; otherwise only the one right before a dropped clause.
fn clean_sentence(body: &str, trim_all: bool) -> Option<String> {
    let (clauses, tail) = split_clauses(body);
    let flagged: Vec<bool> = clauses.iter().map(|c| has_code_ref(&c.text)).collect();
    if !flagged.iter().any(|f| *f) && !trim_all {
        return None;
    }
    let mut out = String::new();
    let mut open = 0usize;
    let mut dropped_since = false;
    let mut dropped_lead = String::new();
    let mut kept_clauses: Vec<usize> = Vec::new();
    for (index, (clause, flag)) in clauses.iter().zip(&flagged).enumerate() {
        let before_dropped = flagged.get(index + 1).copied().unwrap_or(false);
        let kept = if *flag {
            tail_remainder(&clause.text).unwrap_or_default()
        } else {
            trim_dangling(&clause.text, trim_all || before_dropped)
        };
        if kept.is_empty() {
            if !dropped_since {
                dropped_lead = clause.lead.clone();
            }
            dropped_since = true;
            continue;
        }
        if out.is_empty() {
            out = kept;
            if clause.lead.contains('(') {
                open += 1;
                out = format!("({out}");
            }
        } else if !dropped_since {
            out.push_str(&render_lead(&clause.lead, &mut open));
            out.push_str(&kept);
        } else {
            let closes = clause.lead.contains(')');
            if closes && open > 0 {
                open -= 1;
                out.push(')');
            }
            let plain_close = clause.lead.chars().all(|c| c == ')');
            let enclosed = dropped_lead.contains('(') && !dropped_lead.contains([',', ';', ':']);
            if plain_close && enclosed {
                out.push(' ');
            } else {
                out.push_str(", ");
            }
            out.push_str(&kept);
        }
        dropped_since = false;
        kept_clauses.push(index);
    }
    let _ = tail;
    // "Note: PR #12 merged." must not shrink to a bare label "Note.".
    if !trim_all && kept_clauses.len() == 1 {
        let index = kept_clauses[0];
        let one_word = clauses[index].text.split_whitespace().count() == 1;
        let label = clauses
            .get(index + 1)
            .is_some_and(|c| c.lead.starts_with(':'));
        if one_word && label {
            return Some(String::new());
        }
    }
    out.push_str(&")".repeat(open));
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    Some(out.replace(" ,", ","))
}

/// One sentence with every clause that holds a code reference dropped whole.
/// A sentence with nothing readable left keeps its own words with the
/// references taken out, and never ends on a dangling word.
fn sentence_clauses(body: &str) -> String {
    match clean_sentence(body, false) {
        None => body.trim().to_string(),
        Some(kept) if !kept.trim().is_empty() => kept,
        Some(_) => clean_sentence(&strip_refs(body), true).unwrap_or_default(),
    }
}

const PREPOSITIONS: &[&str] = &[
    "on", "in", "at", "to", "for", "with", "from", "by", "of", "into", "onto", "via", "about",
    "out",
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
/// something that cannot be one ("on and", "the is", "for before", "is;").
/// Compared before and after cleaning: only new holes count.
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
                || (OBJECT_VERBS.contains(&w.as_str())
                    && (next_is(CONJUNCTIONS) || next_is(&["for"]))),
        );
    }
    holes
}

/// The first sentence of `text`, cleaned, cut at a word boundary to `max`
/// characters with an ellipsis. Cleaning comes first so an id is never half
/// kept by the cut.
pub fn plain_fallback(text: &str, max: usize) -> String {
    let text = clean(text);
    let end = text
        .char_indices()
        .find(|(i, c)| {
            matches!(c, '。' | '！' | '？')
                || (matches!(c, '.' | '!' | '?') && text[i + c.len_utf8()..].starts_with(' '))
        })
        .map(|(i, c)| i + c.len_utf8())
        .unwrap_or(text.len());
    let sentence = text[..end].trim();
    if sentence.chars().count() <= max {
        return sentence.to_string();
    }
    let cut: String = sentence.chars().take(max).collect();
    let cut = match cut.rfind(char::is_whitespace) {
        Some(i) if i > max / 2 => &cut[..i],
        _ => cut.as_str(),
    };
    format!("{}…", cut.trim_end_matches([' ', ',', ';', ':', '.', '-']))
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

    /// Shared with src/components/memory/space-detail/briefText.test.ts: both
    /// sides must give the same text for every line.
    #[test]
    fn shared_fixture_lines_read_the_same_as_the_web_copy() {
        let cases: Vec<(String, String)> = serde_json::from_str(include_str!(
            "../../../src/components/memory/space-detail/briefText.fixtures.json"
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
    fn prose_stays_and_real_leftovers_clean() {
        for keep in [
            "Check which branch this was based on.",
            "The folder it was created in, then more",
            "Look at on-call rotation first",
        ] {
            assert_eq!(clean(keep), keep);
        }
        assert_eq!(clean("built on claude/tile-states"), "");
        assert_eq!(
            clean("Work (built on claude/rules-tiles /) done"),
            "Work done"
        );
        assert_eq!(clean("pushed on claude/rules-tiles"), "");
        assert_eq!(clean("Tiles shipped in –, done"), "Tiles, done");
        assert_eq!(clean("Tiles opened: at, done"), "Tiles, done");
        assert_eq!(
            clean("It was pushed at a1b2c3d4 on main"),
            "It was pushed on main"
        );
    }

    #[test]
    fn names_with_a_keyword_or_without_go_and_plain_words_stay() {
        assert_eq!(
            clean("Pushed on branch claude/space-x today."),
            "Pushed today."
        );
        assert_eq!(clean("Fix (see 9f3a2b1c0d) now"), "Fix (see) now");
        assert_eq!(clean("Merged abc1234 and head deadbeef1."), "Merged.");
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
    fn verb_branch_phrases_and_their_gaps_go() {
        assert_eq!(
            clean("Tiles done, built on claude/tile-states."),
            "Tiles done."
        );
        assert_eq!(
            clean("Tiles (built on claude/rules-tiles /) done"),
            "Tiles done"
        );
        assert_eq!(clean("Fix pushed on claude/rules-tiles today"), "Fix today");
        assert_eq!(
            clean("Rules shipped in 1a2b3c4d5, tests pass"),
            "Rules shipped, tests pass"
        );
        assert_eq!(
            clean("Fix pushed at 1a2b3c4d5 on main"),
            "Fix pushed on main"
        );
        assert_eq!(
            clean("Rules shipped in \u{2013}, tests pass"),
            "Rules, tests pass"
        );
        assert_eq!(
            clean("Review opened: at 1a2b3c4d5, then closed"),
            "Review, then closed"
        );
        assert_eq!(
            clean("Works when built on macOS/Windows"),
            "Works when built on macOS/Windows"
        );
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
    }
}
