// SPDX-License-Identifier: Apache-2.0
//! The one check of an AI-written page: does it say only what is behind it,
//! and can a person read it? A new page passes it before it is saved, and
//! lint runs the same check over the pages already in the library
//! ([`odd_pages`]).
//!
//! It only counts; it does not judge meaning. Whether a page is about one
//! thing is asked of the writer before it writes
//! (`steep_new_automatic::pick_subject`).

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;
use wenlan_types::odd_pages::{OddPage, OddPagesResponse};

use crate::db::MemoryDB;
use crate::error::WenlanError;
use crate::read_scope::ReadScope;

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
/// Sources sharing this much of their words, and every number, say the same
/// thing. High on purpose: folding two facts into one loses a page.
const SAME_WORDS: f64 = 0.85;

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
    /// What a person is told about a page that has it.
    fn seen(self) -> &'static str {
        match self {
            Self::Padded => "says far more than its few sources",
            Self::MostlyUncited => "most sentences name no source",
            Self::InternalIds => "shows internal ids",
            Self::CutOff => "stops in the middle of a sentence",
            Self::RawTitle => "the title does not say what it is about",
        }
    }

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

/// The pages an AI wrote in this Space that fail the check, by title. Pages
/// the person edited are theirs and are left out. Reads only.
pub async fn odd_pages(db: &MemoryDB, scope: &ReadScope) -> Result<OddPagesResponse, WenlanError> {
    let mut found = OddPagesResponse::default();
    for page in db.ai_written_pages(scope).await? {
        found.checked += 1;
        let texts = db.get_memory_contents_by_ids(&page.listed).await?;
        // With a source missing, the page may rest on it: length is not judged.
        let sources: Vec<&str> = if texts.len() < page.listed.len() {
            Vec::new()
        } else {
            texts.iter().map(|(_, text)| text.as_str()).collect()
        };
        let problems = page_problems(&page.title, &page.content, &sources);
        if !problems.is_empty() {
            found.pages.push(OddPage {
                page_id: page.id,
                title: page.title,
                reasons: problems.iter().map(|p| p.seen().to_string()).collect(),
            });
        }
    }
    Ok(found)
}

/// Everything wrong with a page. `sources` are the texts it was written from;
/// an empty list means they cannot be read, and then length is not judged.
pub(crate) fn page_problems(title: &str, body: &str, sources: &[&str]) -> Vec<PageProblem> {
    let mut found = Vec::new();
    let source_chars = distinct_sources(sources)
        .iter()
        .map(|text| text.chars().count())
        .sum::<usize>();
    if source_chars > 0 && source_chars < SHORT_SOURCE_CHARS && prose_chars(body) > LONG_BODY_CHARS
    {
        found.push(PageProblem::Padded);
    }
    let (uncited, sentences) = uncited_sentences(body);
    if sentences > 0 && uncited as f64 / sentences as f64 >= MOSTLY_UNCITED {
        found.push(PageProblem::MostlyUncited);
    }
    let ids: HashSet<&str> = text_lines(body)
        .into_iter()
        .flat_map(|line| INTERNAL_ID.find_iter(line))
        .map(|m| m.as_str())
        .collect();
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
            holds_words(text, &source.1)
                || (numbers(words) == numbers(&source.2)
                    && shared_share(words, &source.2) >= SAME_WORDS)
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

/// Whether the longer text says the shorter one word for word: "port 78" is
/// not in "port 7878". Chinese has no spaces to hold the words apart.
fn holds_words(text: &str, part: &str) -> bool {
    if part.is_ascii() {
        format!(" {text} ").contains(&format!(" {part} "))
    } else {
        text.contains(part)
    }
}

/// "Every 4 hours" and "every 6 hours" are two facts.
fn numbers(words: &HashSet<String>) -> HashSet<&str> {
    words
        .iter()
        .map(String::as_str)
        .filter(|word| word.is_ascii() && word.contains(|c: char| c.is_ascii_digit()))
        .collect()
}

/// Every word, short ones included. Chinese and Japanese runs come as two-character pieces.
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

pub(crate) fn is_raw_title(title: &str) -> bool {
    let title = title.trim();
    EMPTY_TITLES.contains(&title.to_lowercase().as_str())
        || is_all_generic_tokens(title)
        || (looks_like_path(title) && !title.contains(char::is_whitespace))
        || looks_like_uuid(title)
        || (looks_like_short_hash(title) && !title.contains(char::is_whitespace))
        || INTERNAL_ID.is_match(title)
        || SECTION_NAME.is_match(title)
}

/// Sections whose lines are not held to a source: what is still open, and the
/// commands and paths kept for an AI.
const UNSOURCED_SECTIONS: &[&str] = &[
    "open questions",
    "未解問題",
    "未解问题",
    "開放問題",
    "开放问题",
    "待解問題",
    "待解问题",
    "details for ai",
    "給 ai 的細節",
    "给 ai 的细节",
];

/// Every line outside code blocks, trimmed, blank ones left out.
fn text_lines(body: &str) -> Vec<&str> {
    let mut in_code = false;
    body.lines()
        .map(str::trim)
        .filter(|line| {
            let fence = line.starts_with("```") || line.starts_with("~~~");
            in_code ^= fence;
            !in_code && !fence && !line.is_empty()
        })
        .collect()
}

/// The lines that state something: no headings, tables or unsourced sections.
fn prose_lines(body: &str) -> Vec<&str> {
    let mut unsourced = false;
    text_lines(body)
        .into_iter()
        .filter(|line| {
            if line.starts_with('#') {
                let heading = line.trim_start_matches('#').trim().to_lowercase();
                unsourced = UNSOURCED_SECTIONS.contains(&heading.as_str());
                return false;
            }
            !unsourced && !line.starts_with(['|', '<'])
        })
        .collect()
}

fn prose_chars(body: &str) -> usize {
    prose_lines(body)
        .into_iter()
        .map(|line| MARKER.replace_all(line, "").chars().count())
        .sum()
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

/// Whether the text stops inside a sentence, a link or a code block. A list
/// item that runs over several lines and a line ending in an address may end
/// without a full stop.
fn is_cut_off(body: &str) -> bool {
    let bare = crate::citations::strip_markers(body);
    let fences = bare
        .lines()
        .filter(|line| line.trim_start().starts_with("```"))
        .count();
    if fences % 2 == 1 || crate::retrieval::integrity::half_wiki_link(&bare).is_some() {
        return true;
    }
    let last_block = bare.rsplit("\n\n").next().unwrap_or(&bare);
    let listed = last_block.trim_start().starts_with(['-', '*', '+'])
        || last_block
            .trim_start()
            .starts_with(|c: char| c.is_ascii_digit());
    let ends_in_address = bare
        .split_whitespace()
        .next_back()
        .is_some_and(|word| word.contains('/'));
    !listed && !ends_in_address && crate::retrieval::integrity::looks_cut_off(&bare)
}

#[cfg(test)]
#[path = "page_check_test.rs"]
mod page_check_test;
