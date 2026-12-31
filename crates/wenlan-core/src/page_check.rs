// SPDX-License-Identifier: Apache-2.0
//! The one check of an AI-written page: does it say only what is behind it,
//! and can a person read it? A new page passes it before it is saved, and
//! lint runs the same check over the pages already in the library
//! ([`odd_pages`]).
//!
//! It only counts; it does not judge meaning. Whether a page is about one
//! thing is asked of the writer before it writes
//! (`steep_new_automatic::keep_on_subject`).

use std::collections::{HashMap, HashSet};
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
/// A long page that names a source for nearly every sentence is not padding.
const NEARLY_ALL_CITED: f64 = 0.1;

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
            Self::InternalIds => "shows codes only Wenlan uses, such as mem_1a2b",
            Self::CutOff => "stops in the middle of a sentence",
            Self::RawTitle => "the title does not say what it is about",
        }
    }

    /// What the writer should change.
    pub(crate) fn fix(self) -> &'static str {
        match self {
            Self::Padded => {
                "it is much longer than its sources; say only what they say, in fewer sentences, each with \
                 its source number"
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

const PAGES_PER_READ: usize = 100;

/// The pages an AI wrote in this Space that fail the check, by title. Pages
/// the person edited are theirs and are left out. Reads only.
pub async fn odd_pages(db: &MemoryDB, scope: &ReadScope) -> Result<OddPagesResponse, WenlanError> {
    let mut found = OddPagesResponse::default();
    // The rules pages Wenlan keeps itself carry ids for its own use.
    let rules: HashSet<String> = db.personal_rule_page_ids().await?.into_iter().collect();
    let mut pages = db.ai_written_pages(scope).await?;
    pages.retain(|page| !rules.contains(&page.id));
    found.checked = pages.len();
    // Sources in one read per batch, whole documents included: one read per
    // page is slow in a large library.
    for batch in pages.chunks(PAGES_PER_READ) {
        let ids: HashSet<&String> = batch.iter().flat_map(|page| &page.listed).collect();
        let ids: Vec<String> = ids.into_iter().cloned().collect();
        // A damaged document must not hide the other pages: its batch is then
        // judged on the text alone.
        let texts: HashMap<String, String> = db
            .get_refresh_source_contents_by_ids(&ids)
            .await
            .unwrap_or_else(|error| {
                log::warn!("[page-check] sources unreadable: {error}");
                Vec::new()
            })
            .into_iter()
            .collect();
        for page in batch {
            // With a source missing, the page may rest on it: length is not
            // judged.
            let sources: Vec<&str> = page
                .listed
                .iter()
                .map(|id| texts.get(id).map(String::as_str))
                .collect::<Option<_>>()
                .unwrap_or_default();
            let mut problems = page_problems(&page.title, &page.content, &sources);
            if page.creation_kind == "authored" {
                // An AI tool writes from the conversation, and need not cite.
                problems.retain(|problem| {
                    !matches!(problem, PageProblem::MostlyUncited | PageProblem::Padded)
                });
            }
            if !problems.is_empty() {
                found.pages.push(OddPage {
                    page_id: page.id.clone(),
                    title: page.title.clone(),
                    space: page.space.clone(),
                    reasons: problems.iter().map(|p| p.seen().to_string()).collect(),
                });
            }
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
    let (uncited, sentences) = uncited_sentences(body);
    let uncited_share = uncited as f64 / sentences.max(1) as f64;
    if source_chars > 0
        && source_chars < SHORT_SOURCE_CHARS
        && prose_chars(body) > LONG_BODY_CHARS
        && uncited_share > NEARLY_ALL_CITED
    {
        found.push(PageProblem::Padded);
    }
    if sentences > 0 && uncited_share >= MOSTLY_UNCITED {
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

/// The sources without the ones another says word for word: two copies of one
/// sentence are one source. Reworded copies count apart, because one changed
/// word ("staging", "production") can make another fact.
pub(crate) fn distinct_sources<'a>(sources: &[&'a str]) -> Vec<&'a str> {
    let mut by_length: Vec<(&str, String)> = sources
        .iter()
        .map(|text| (*text, plain(text)))
        .filter(|(_, plain)| !plain.is_empty())
        .collect();
    by_length.sort_by_key(|(_, plain)| std::cmp::Reverse(plain.len()));
    let mut kept: Vec<(&str, String)> = Vec::new();
    for source in by_length {
        if !kept.iter().any(|(_, text)| says(text, &source.1)) {
            kept.push(source);
        }
    }
    kept.into_iter().map(|(text, _)| text).collect()
}

/// Lowercase letters and digits, one space between words.
fn plain(text: &str) -> String {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whether `text` holds `part` without cutting a word or a number: "port 78"
/// is not in "port 7878", nor "4小時" in "14小時".
fn says(text: &str, part: &str) -> bool {
    let joined = |a: Option<char>, b: Option<char>| {
        let spaced = |c: Option<char>| {
            c.is_some_and(|c| {
                c.is_alphanumeric()
                    && !crate::faithfulness::is_cjk_piece(c.encode_utf8(&mut [0; 4]))
            })
        };
        spaced(a) && spaced(b)
    };
    text.match_indices(part).any(|(at, _)| {
        let end = at + part.len();
        !joined(text[..at].chars().next_back(), part.chars().next())
            && !joined(part.chars().next_back(), text[end..].chars().next())
    })
}

static INTERNAL_ID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:mem_[0-9a-f]{8,}|(?:mem|import|page)_[0-9a-f]{8}-[0-9a-f-]{8,}[0-9a-z_]*)")
        .expect("static regex")
});
static SECTION_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bsection_h\d").expect("static regex"));
static MARKER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\d+\]").expect("static regex"));
/// A marker after the full stop, or its closing quote, belongs to the sentence
/// before it.
static MARKER_AFTER_STOP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"([.!?。！？]+["'”’」』）)*]*)\s*((?:(?:\[\d+\]|\[+[^\[\]]*(?:\b(?:mem|import|merged|page)_[0-9a-f]{8}|::/)[^\[\]]*\]+)\s*)+)"#).expect("static regex")
});
/// What names where a sentence comes from: a source number, a web address, or
/// what earlier versions wrote there, an item id or `vault::/note.md::0`.
static NAMES_SOURCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\[\d+\]|https?://|\b(?:mem|import|merged|page)_[0-9a-f]{8}|::/")
        .expect("static regex")
});
static LIST_ITEM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:[-*+]|\d+[.)])\s").expect("static regex"));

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

/// Sections whose lines are not held to a source: what is still open, and
/// [`AI_SECTIONS`].
pub(crate) const OPEN_SECTIONS: &[&str] = &[
    "open questions",
    "未解問題",
    "未解问题",
    "開放問題",
    "开放问题",
    "待解問題",
    "待解问题",
];
/// The commands and paths kept for an AI: these need no full stop either.
const AI_SECTIONS: &[&str] = &["details for ai", "給 ai 的細節", "给 ai 的细节"];

/// Every line outside code blocks, trimmed, blank ones left out.
fn text_lines(body: &str) -> Vec<&str> {
    let mut in_code = false;
    body.lines()
        .map(str::trim)
        .filter(|line| {
            let fence = is_fence(line);
            in_code ^= fence;
            !in_code && !fence && !line.is_empty()
        })
        .collect()
}

/// The paragraphs and list items that state something, each on one line
/// however the writer wrapped it: no headings, tables or [`OPEN_SECTIONS`].
fn passages(body: &str) -> Vec<String> {
    let mut passages: Vec<String> = Vec::new();
    let (mut in_code, mut unsourced, mut fresh) = (false, false, true);
    for line in body.lines().map(str::trim) {
        let fence = is_fence(line);
        in_code ^= fence;
        if let Some(heading) = heading(line).filter(|_| !in_code) {
            unsourced = OPEN_SECTIONS.contains(&heading.as_str())
                || AI_SECTIONS.contains(&heading.as_str());
            // An empty passage: a source named above does not reach below.
            passages.push(String::new());
        }
        if in_code || fence || line.is_empty() || line.starts_with(['#', '|', '<']) {
            fresh = true;
            continue;
        }
        if unsourced {
            continue;
        }
        match passages.last_mut() {
            Some(last) if !fresh && !LIST_ITEM.is_match(line) => {
                last.push(' ');
                last.push_str(line);
            }
            _ => passages.push(line.to_string()),
        }
        fresh = false;
    }
    passages
}

fn is_fence(line: &str) -> bool {
    line.starts_with("```") || line.starts_with("~~~")
}

fn heading(line: &str) -> Option<String> {
    line.starts_with('#')
        .then(|| line.trim_start_matches('#').trim().to_lowercase())
}

fn prose_chars(body: &str) -> usize {
    passages(body)
        .iter()
        .map(|text| MARKER.replace_all(text, "").chars().count())
        .sum()
}

/// `(sentences without a source number, all sentences)`. A list under a line
/// that names its source ("It needs [1]:") has that source.
fn uncited_sentences(body: &str) -> (usize, usize) {
    let (mut uncited, mut all) = (0, 0);
    let mut list_is_cited = false;
    for passage in passages(body) {
        let listed = LIST_ITEM.is_match(&passage);
        if !listed {
            let bare = MARKER.replace_all(&passage, "");
            list_is_cited =
                bare.trim_end().ends_with([':', '：']) && NAMES_SOURCE.is_match(&passage);
        }
        let line = MARKER_AFTER_STOP.replace_all(&passage, "$2$1 ");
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
                let cited = NAMES_SOURCE.is_match(sentence) || (listed && list_is_cited);
                uncited += usize::from(!cited);
            }
        }
    }
    (uncited, all)
}

/// Whether the text stops inside a sentence, a link or a code block. A list
/// item that runs over several lines, a line ending in an address and a
/// command kept for an AI may end without a full stop.
fn is_cut_off(body: &str) -> bool {
    let bare = crate::citations::strip_markers(body);
    if bare.lines().filter(|line| is_fence(line.trim())).count() % 2 == 1 {
        return true;
    }
    let text = text_lines(&bare);
    if text
        .iter()
        .any(|line| crate::retrieval::integrity::half_wiki_link(line).is_some())
    {
        return true;
    }
    prose_can_be_cut_off(&bare, &text) && crate::retrieval::integrity::looks_cut_off(&bare)
}

// Shared with the write guard: these endings are normal even without punctuation.
pub(crate) fn prose_can_be_cut_off(bare: &str, text: &[&str]) -> bool {
    let ends_for_ai = text
        .iter()
        .rev()
        .find_map(|line| heading(line))
        .is_some_and(|heading| AI_SECTIONS.contains(&heading.as_str()));
    let last_block = bare.trim_end().rsplit("\n\n").next().unwrap_or(&bare);
    let listed = LIST_ITEM.is_match(last_block.trim_start());
    let ends_in_address = bare
        .split_whitespace()
        .next_back()
        .is_some_and(|word| word.contains('/'));
    !ends_for_ai && !listed && !ends_in_address
}

/// What a text leaves unfinished: an open code block, each half link, and a
/// last line that stops inside a sentence.
pub(crate) fn cut_off_parts(body: &str) -> (bool, Vec<String>, Option<String>) {
    let bare = crate::citations::strip_markers(body);
    let open_block = bare
        .lines()
        .filter(|line| !line.starts_with("    ") && !line.starts_with('\t'))
        .filter(|line| is_fence(line.trim()))
        .count()
        % 2
        == 1;
    let mut links = Vec::new();
    let mut in_code = false;
    let last = bare
        .lines()
        .enumerate()
        .rfind(|(_, line)| !line.trim().is_empty());
    for (index, line) in bare.lines().enumerate() {
        if line.starts_with("    ") || line.starts_with('\t') {
            continue;
        }
        if is_fence(line.trim()) {
            in_code = !in_code;
            continue;
        }
        if in_code || line.trim_start().starts_with('$') {
            continue;
        }
        let mut rest = line;
        let is_last = last.is_some_and(|(last, _)| index == last);
        while let Some(link) = crate::retrieval::integrity::tool_half_link(rest, is_last) {
            links.push(link.to_string());
            let end = rest.find(link).unwrap() + link.len();
            rest = &rest[end..];
        }
    }
    let ending = last
        .map(|(_, line)| line)
        .filter(|line| !line.starts_with("    ") && !line.starts_with('\t'))
        .map(str::trim)
        .filter(|line| !is_fence(line) && !line.starts_with('$'))
        .filter(|line| {
            prose_can_be_cut_off(&bare, &text_lines(&bare))
                && crate::retrieval::integrity::looks_cut_off(line)
        })
        .map(str::to_string);
    (open_block, links, ending)
}

#[cfg(test)]
#[path = "page_check_test.rs"]
mod page_check_test;
