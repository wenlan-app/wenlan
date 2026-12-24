// SPDX-License-Identifier: Apache-2.0
//! The one check of an AI-written page: does it say only what is behind it,
//! and can a person read it? A new page passes it before it is saved, and lint
//! runs the same check over the pages already in the library.
//!
//! It only counts; it does not judge meaning. Whether a page is about one
//! thing is asked of the writer before it writes
//! (`steep_new_automatic::pick_subject`).

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;

use crate::refinery::helpers::{
    is_all_generic_tokens, looks_like_path, looks_like_short_hash, looks_like_uuid,
};

// The cutoffs below come from 57 pages of a real library labelled by hand
// (2026-12-24). None of them caught a page labelled good; on new pages expect
// a few misses.

/// A page longer than this needs more than [`SHORT_SOURCE_CHARS`] behind it.
const LONG_BODY_CHARS: usize = 800;
const SHORT_SOURCE_CHARS: usize = 600;
/// Share of sentences without a source number at which a page is mostly unsourced.
const MOSTLY_UNCITED: f64 = 0.7;
/// One id in a page may be its subject; two are leftovers.
const MANY_IDS: usize = 2;
/// Sources sharing this much of their words say the same thing.
const SAME_WORDS: f64 = 0.55;
/// A last line shorter than this may be a label rather than a sentence.
const FULL_LINE_CHARS: usize = 40;

/// One thing wrong with a page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum PageProblem {
    /// Far more text than its sources hold.
    Padded,
    /// Most sentences name no source.
    MostlyUncited,
    /// Wenlan's own item ids in the text.
    InternalIds,
    /// The text stops in the middle of a sentence.
    CutOff,
    /// The title is an id, a path or a word that says nothing.
    RawTitle,
}

impl PageProblem {
    /// What the writer should change.
    pub(crate) fn fix(self) -> &'static str {
        match self {
            Self::Padded => {
                "it is much longer than its sources; say only what they say, in fewer sentences"
            }
            Self::MostlyUncited => {
                "most sentences have no source number; put [N] on each sentence that states a \
                 fact, and drop the ones no source says"
            }
            Self::InternalIds => "it shows internal ids (mem_…, import_…); take them out",
            Self::CutOff => "it stops in the middle of a sentence; finish it",
            Self::RawTitle => {
                "the title is an id, a path or a word that says nothing; name what the page is about"
            }
        }
    }
}

/// Everything wrong with a page. `sources` are the texts it was written from;
/// an empty list means they cannot be read, and then length is not judged.
pub(crate) fn page_problems(title: &str, body: &str, sources: &[&str]) -> Vec<PageProblem> {
    let mut found = Vec::new();
    let source_chars = distinct_sources(sources)
        .iter()
        .map(|text| text.chars().count())
        .sum::<usize>();
    if source_chars > 0
        && source_chars < SHORT_SOURCE_CHARS
        && crate::citations::strip_markers(body).chars().count() > LONG_BODY_CHARS
    {
        found.push(PageProblem::Padded);
    }
    let (uncited, sentences) = uncited_sentences(body);
    if sentences > 0 && uncited as f64 / sentences as f64 >= MOSTLY_UNCITED {
        found.push(PageProblem::MostlyUncited);
    }
    let ids: HashSet<&str> = INTERNAL_ID.find_iter(body).map(|m| m.as_str()).collect();
    if ids.len() >= MANY_IDS {
        found.push(PageProblem::InternalIds);
    }
    if is_cut_off(body) {
        found.push(PageProblem::CutOff);
    }
    if is_raw_title(title) {
        found.push(PageProblem::RawTitle);
    }
    found
}

/// The sources without the ones that repeat another: the longest of each
/// repeated text stays. Two copies of one sentence are one source.
pub(crate) fn distinct_sources<'a>(sources: &[&'a str]) -> Vec<&'a str> {
    let mut by_length: Vec<(&str, String, HashSet<String>)> = sources
        .iter()
        .map(|text| (*text, plain(text), words(text)))
        .filter(|(_, plain, _)| !plain.is_empty())
        .collect();
    by_length.sort_by_key(|(_, plain, _)| std::cmp::Reverse(plain.len()));
    let mut kept: Vec<(&str, String, HashSet<String>)> = Vec::new();
    for source in by_length {
        let repeats = kept.iter().any(|(_, text, words)| {
            text.contains(&source.1) || shared_share(words, &source.2) >= SAME_WORDS
        });
        if !repeats {
            kept.push(source);
        }
    }
    kept.into_iter().map(|(text, _, _)| text).collect()
}

/// Lowercase letters and digits, one space between words.
fn plain(text: &str) -> String {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Every word, numbers and short words included: "4 hours" and "6 hours" are
/// two facts. Chinese and Japanese runs come as two-character pieces.
fn words(text: &str) -> HashSet<String> {
    let mut words: HashSet<String> = plain(text).split(' ').map(str::to_string).collect();
    words.extend(
        crate::faithfulness::content_tokens(text)
            .into_iter()
            .filter(|token| crate::faithfulness::is_cjk_piece(token)),
    );
    words
}

fn shared_share(a: &HashSet<String>, b: &HashSet<String>) -> f64 {
    let shared = a.intersection(b).count();
    let all = a.len() + b.len() - shared;
    if all == 0 {
        return 0.0;
    }
    shared as f64 / all as f64
}

static INTERNAL_ID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:mem_[0-9a-f]{8,}|(?:mem|import|page)_[0-9a-f]{8}-[0-9a-f-]{8,}[0-9a-z_]*)")
        .expect("static regex")
});
static SECTION_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bsection_h\d").expect("static regex"));
static MARKER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\d+\]").expect("static regex"));
/// A marker after the full stop belongs to the sentence before it.
static MARKER_AFTER_STOP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"([.!?。！？]+)\s*((?:\[\d+\]\s*)+)").expect("static regex"));

/// Words that name a page no better than no title.
const EMPTY_TITLES: &[&str] = &[
    "overview", "summary", "page", "section", "概覽", "總覽", "概览",
];

fn is_raw_title(title: &str) -> bool {
    let title = title.trim();
    EMPTY_TITLES.contains(&title.to_lowercase().as_str())
        || is_all_generic_tokens(title)
        || looks_like_path(title)
        || looks_like_uuid(title)
        || (looks_like_short_hash(title) && !title.contains(char::is_whitespace))
        || INTERNAL_ID.is_match(title)
        || SECTION_NAME.is_match(title)
}

/// The lines that state something: no headings, code, tables or open questions.
fn prose_lines(body: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let (mut in_code, mut in_questions) = (false, false);
    for line in body.lines().map(str::trim) {
        if line.starts_with("```") || line.starts_with("~~~") {
            in_code = !in_code;
        } else if in_code || line.is_empty() || line.starts_with('|') || line.starts_with("<!--") {
        } else if let Some(heading) = line.strip_prefix('#') {
            let heading = heading.trim_start_matches('#').trim();
            in_questions = heading.eq_ignore_ascii_case("open questions");
        } else if !in_questions {
            lines.push(line);
        }
    }
    lines
}

/// `(sentences without a source number, all sentences)`.
fn uncited_sentences(body: &str) -> (usize, usize) {
    let (mut uncited, mut all) = (0, 0);
    for line in prose_lines(body) {
        let line = MARKER_AFTER_STOP.replace_all(line, "$2$1 ");
        let cjk = crate::faithfulness::cjk_sentence_starts(&line);
        for (mut start, end) in crate::faithfulness::sentence_spans(&line) {
            let mut cuts: Vec<usize> = cjk
                .iter()
                .copied()
                .filter(|cut| (start + 1..end).contains(cut))
                .collect();
            cuts.push(end);
            for cut in cuts {
                let sentence = &line[start..cut];
                start = cut;
                let text = MARKER.replace_all(sentence, "");
                let text = text.trim();
                let asks = line[cut..].starts_with('?') || text.ends_with(['?', '？']);
                if text.chars().filter(|c| c.is_alphanumeric()).count() < 8
                    || text.ends_with([':', '：'])
                    || asks
                {
                    continue;
                }
                all += 1;
                uncited += usize::from(!MARKER.is_match(sentence));
            }
        }
    }
    (uncited, all)
}

/// Whether the last line is a sentence without an end. A heading, a list item,
/// a table or code may end without a full stop.
fn is_cut_off(body: &str) -> bool {
    let bare = MARKER.replace_all(body.trim_end(), "");
    let Some(last) = bare.trim_end().lines().last().map(str::trim) else {
        return false;
    };
    let open_code = body
        .lines()
        .filter(|line| line.trim_start().starts_with("```"))
        .count()
        % 2
        == 1;
    if open_code || last.rfind("[[") > last.rfind("]]") {
        return true;
    }
    let listed = last.starts_with(['#', '-', '*', '+', '|', '>', '`', '<', '!'])
        || last.starts_with(|c: char| c.is_ascii_digit());
    !listed
        && last.chars().count() >= FULL_LINE_CHARS
        && last
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || [',', '，', '、', '(', '（', '-'].contains(&c))
}

#[cfg(test)]
#[path = "page_check_test.rs"]
mod page_check_test;
