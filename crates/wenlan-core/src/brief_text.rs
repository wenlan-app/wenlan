// SPDX-License-Identifier: Apache-2.0
//! A Brief item as a person reads it when the night has not written its plain
//! line yet (UX-SPACE-2): the AI's own words with PR and issue numbers, commit
//! ids, branch and worktree names, paths and session ids taken out, then cut
//! to a short first sentence. Display only: the Brief text itself, and what an
//! AI tool reads, are never changed.

use regex::{Captures, Regex};
use std::sync::LazyLock;

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("brief text pattern")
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

/// The text with the ids a person never needs taken out.
pub fn clean(text: &str) -> String {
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
    out = PR_NUMBER.replace_all(&out, "").into_owned();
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
        assert_eq!(clean("Merged abc1234 and head deadbeef1."), "Merged and.");
        assert_eq!(
            clean("Keep the branch up-to-date."),
            "Keep the branch up-to-date."
        );
        assert_eq!(clean("A defaced page"), "A defaced page");
        assert_eq!(clean("Closed issue #77 and PR #12."), "Closed and.");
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
