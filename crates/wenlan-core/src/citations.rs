// SPDX-License-Identifier: Apache-2.0
//! Per-claim citation numbering, marker parsing, and union-calibrated
//! verification (pure functions), plus the annotate-only backfill sweep that
//! drains legacy (`citations IS NULL`) pages. See
//! `docs/superpowers/specs/2026-07-03-per-claim-citations-design.md`.

use std::sync::Arc;
use std::sync::LazyLock;

use regex::Regex;
use wenlan_types::pages::PageCitation;

use crate::db::MemoryDB;
use crate::llm_provider::{LlmProvider, LlmRequest};
use crate::prompts::PromptRegistry;
use crate::WenlanError;

/// Cap on source text length embedded in the numbered block, matching
/// `MEM_SNIPPET_CAP` in `synthesis/distill.rs`.
pub(crate) const SOURCE_TEXT_CAP: usize = 800;

// Module-level `LazyLock` statics so each pattern compiles once, matching the
// idiom at `temporal_query.rs:38-54`.
static RE_DOUBLE_SPACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r" {2,}").unwrap());
static RE_SPACED_MARKER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[\s*(\d+)\s*\]").unwrap());
static RE_COMMA_MARKER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[(\d+(?:\s*,\s*\d+)+)\]").unwrap());
/// Shared by `strip_out_of_range` and `process_citation_output`.
static RE_MARKER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[(\d+)\]").unwrap());
static RE_FENCE_MARK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^ {0,3}(?:`{3,}|~{3,})(\[\d+\])[ \t]*\r?$").unwrap());
static RE_PARAGRAPH_BREAK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n\s*\n").unwrap());
static RE_WHITESPACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());

/// One numbered source available for citation at distill time.
#[derive(Clone)]
pub struct NumberedSource {
    pub index: u32,
    pub source_kind: String,
    pub locator: String,
    pub text: String,
}

/// Resolve the typed `page_evidence.source_kind` for a source row shape.
///
/// Maps a citing source row (`source` / `source_agent` / `source_id` columns)
/// to the `page_evidence.source_kind` CHECK domain
/// (`'memory' | 'external_url' | 'external_file' | 'authored'`, db.rs:5873).
/// Replaces the ten hardcoded `'memory'` literals at the page-evidence
/// emitters; PageWrite (the atomic-citations task) is the one wiring site.
///
/// Precedence (first match wins):
/// 1. `authored` — `source` or `source_agent` == `"authored"` (human-owned
///    content promoted into evidence).
/// 2. `external_url` — a URL-shaped `source_id` (webpage captures set
///    `source_id = url`, ingest_routes.rs:118).
/// 3. `external_file` — a folder document: `source_agent == "folder"` with the
///    `{source_id}::{provenance}` id shape stamped by
///    `sources::directory::document_source_id` (directory.rs:372).
/// 4. `memory` — everything else (plain agent captures).
///
/// Intentionally pure so PageWrite can call it while holding no DB lock and
/// doing no I/O.
pub fn resolve_page_evidence_source_kind(
    source: &str,
    source_agent: Option<&str>,
    source_id: &str,
) -> &'static str {
    if source.eq_ignore_ascii_case("authored")
        || source_agent.is_some_and(|agent| agent.eq_ignore_ascii_case("authored"))
    {
        return "authored";
    }

    if source_id.starts_with("http://") || source_id.starts_with("https://") {
        return "external_url";
    }

    if source_agent.is_some_and(|agent| agent.eq_ignore_ascii_case("folder"))
        && source_id.contains("::")
    {
        return "external_file";
    }

    "memory"
}

/// List a page's sources so the nth one is the source its text cites as `[n]`.
/// Tools pass this list back when they rewrite a page, and a write reads `[n]`
/// as the nth id, so another order would cite the wrong source. Sources the
/// text does not cite keep the page's own id order, fill the numbers it does
/// not use, then follow. A number stays off its place only when a cited source
/// is gone with nothing to fill its slot, or one source has two numbers; the
/// page's citations still name the right one.
pub fn sources_in_marker_order(
    mut sources: Vec<wenlan_types::PageSourceWithMemory>,
    page_source_ids: &[String],
    citations: &[PageCitation],
) -> Vec<wenlan_types::PageSourceWithMemory> {
    sources.sort_by_key(|source| {
        page_source_ids
            .iter()
            .position(|id| *id == source.source.memory_source_id)
            .unwrap_or(usize::MAX)
    });
    in_marker_order(sources, |s| &s.source.memory_source_id, citations)
}

/// A page's own source ids in the order [`sources_in_marker_order`] lists them.
pub fn source_ids_in_marker_order(ids: &[String], citations: &[PageCitation]) -> Vec<String> {
    in_marker_order(ids.to_vec(), |id| id, citations)
}

fn in_marker_order<T>(
    sources: Vec<T>,
    id: impl Fn(&T) -> &String,
    citations: &[PageCitation],
) -> Vec<T> {
    let mut cited = std::collections::BTreeMap::new();
    let mut uncited = std::collections::VecDeque::new();
    for source in sources {
        let marker = citations
            .iter()
            .filter(|c| c.locator == *id(&source))
            .map(|c| c.marker)
            .find(|marker| !cited.contains_key(marker));
        match marker {
            Some(marker) => {
                cited.insert(marker, source);
            }
            None => uncited.push_back(source),
        }
    }
    let mut ordered = Vec::with_capacity(cited.len() + uncited.len());
    for (marker, source) in cited {
        while ordered.len() + 1 < marker as usize {
            let Some(filler) = uncited.pop_front() else {
                break;
            };
            ordered.push(filler);
        }
        ordered.push(source);
    }
    ordered.extend(uncited);
    ordered
}

/// Render the numbered source block fed to the LLM prompt: `"[1] text\n\n[2] text"`.
/// Source text is capped at `SOURCE_TEXT_CAP` chars (char-safe).
pub fn build_numbered_block(sources: &[NumberedSource]) -> String {
    sources
        .iter()
        .map(|s| {
            let capped: String = s.text.chars().take(SOURCE_TEXT_CAP).collect();
            format!("[{}] {}", s.index, capped)
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Render full numbered source text for candidate page synthesis. Callers must
/// enforce the provider's complete input budget before sending this block.
pub(crate) fn build_numbered_block_full(sources: &[NumberedSource]) -> String {
    let allowed_ids = if sources.is_empty() {
        "none".to_string()
    } else {
        sources
            .iter()
            .map(|source| format!("[{}]", source.index))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut block = format!("Available citation IDs: {allowed_ids}.\n\n");
    for (position, source) in sources.iter().enumerate() {
        if position > 0 {
            block.push_str("\n\n");
        }
        block.push_str(&format!("--- BEGIN SOURCE [{}] ---\n", source.index));
        block.push_str(&source.text);
        block.push_str(&format!("\n--- END SOURCE [{}] ---", source.index));
    }
    block
}

/// Byte spans of every `[N]` marker in `body`, in order. The k-th span is
/// citation occurrence k of a body stored with its citation map.
pub(crate) fn marker_spans(body: &str) -> Vec<(usize, usize)> {
    let code = code_ranges(body);
    RE_MARKER
        .find_iter(body)
        .filter(|m| !code.iter().any(|(range, _)| range.contains(&m.start())))
        .map(|m| (m.start(), m.end()))
        .collect()
}

pub(crate) fn raw_marker_spans(text: &str) -> Vec<(usize, usize)> {
    RE_MARKER
        .find_iter(text)
        .map(|m| (m.start(), m.end()))
        .collect()
}

pub(crate) fn strip_raw_markers(text: &str) -> String {
    RE_MARKER.replace_all(text, "").into_owned()
}

/// Remove numeric citation markers while preserving all unrelated formatting.
/// Around a removed marker, consume one adjacent space when two would meet and
/// remove a trailing space before punctuation, a line break, or end of input.
/// Unlike `strip_markers`, this is suitable for a shared projection: it does
/// not trim the page or normalize other whitespace.
pub(crate) fn strip_member_citation_markers(body: &str) -> String {
    strip_member_citation_range(body, 0, body.len())
}

fn strip_member_citation_range(body: &str, from: usize, to: usize) -> String {
    let mut out = String::with_capacity(to - from);
    let mut cursor = from;
    for (start, end) in marker_spans(body)
        .into_iter()
        .filter(|&(start, end)| start >= from && end <= to)
    {
        out.push_str(&body[cursor..start]);
        cursor = end;
        if out.ends_with(' ') {
            match body[end..to].chars().next() {
                Some(' ') => cursor += 1,
                None | Some('.' | ',' | ';' | ':' | '!' | '?' | '\n' | '\r') => {
                    out.pop();
                }
                _ => {}
            }
        }
    }
    out.push_str(&body[cursor..to]);
    out
}

/// Why a member save is refused when its unchanged text cannot be matched to
/// the host's cited text without guessing.
pub const MEMBER_CITATION_CONFLICT: &str =
    "This save repeats or moves cited text. Keep cited paragraphs in place and save again.";

/// Restore source markers on a member's save of a marker-free projection.
///
/// Paragraphs that are unchanged and unique in both bodies are matched first
/// and keep their markers and checked state. A cited sentence in any other
/// paragraph keeps its source only when its text occurs once in the unmatched
/// text of each body, and is re-checked. A cited sentence the member removed
/// or reworded loses its source. Anything else would be a guess: matched
/// paragraphs out of order, or a cited sentence that the save repeats or
/// moves past a matched paragraph. Those saves are refused with a conflict.
/// A malformed or stale source map restores nothing (`Ok(None)`).
pub(crate) fn restore_unchanged_member_sentence_markers(
    old_body: &str,
    projected_body: &str,
    old_citations: &[PageCitation],
) -> Result<Option<(String, Vec<PageCitation>)>, WenlanError> {
    use std::collections::HashMap;

    let conflict = || WenlanError::Conflict(MEMBER_CITATION_CONFLICT.into());
    let old_markers = marker_spans(old_body);
    if old_citations.is_empty() {
        return Ok(None);
    }
    let mut by_occurrence = vec![None; old_markers.len()];
    for citation in old_citations {
        let Some(index) = citation
            .occurrence
            .checked_sub(1)
            .and_then(|index| usize::try_from(index).ok())
        else {
            return Ok(None);
        };
        let Some(slot) = by_occurrence.get_mut(index) else {
            return Ok(None);
        };
        let (start, end) = old_markers[index];
        let Ok(marker) = old_body[start + 1..end - 1].parse::<u32>() else {
            return Ok(None);
        };
        if marker == 0
            || marker != citation.marker
            || slot.is_some()
            || citation.locator.trim().is_empty()
            || !matches!(
                citation.source_kind.as_str(),
                "memory" | "external_file" | "external_url" | "authored"
            )
        {
            return Ok(None);
        }
        *slot = Some(citation);
    }
    let records_in = |start: usize, end: usize| {
        let first = old_markers.partition_point(|&(s, _)| s < start);
        let last = old_markers.partition_point(|&(_, e)| e <= end);
        first..last
    };

    fn paragraphs(body: &str) -> Vec<(usize, usize)> {
        let mut spans = Vec::new();
        let mut start = 0;
        for boundary in RE_PARAGRAPH_BREAK.find_iter(body) {
            spans.push((start, boundary.start()));
            start = boundary.end();
        }
        spans.push((start, body.len()));
        spans
    }
    fn paragraph_of(spans: &[(usize, usize)], offset: usize) -> usize {
        spans
            .partition_point(|&(_, end)| end < offset)
            .min(spans.len() - 1)
    }
    let old_paragraphs = paragraphs(old_body);
    let new_paragraphs = paragraphs(projected_body);
    let old_keys: Vec<String> = old_paragraphs
        .iter()
        .map(|&(s, e)| strip_member_citation_range(old_body, s, e))
        .collect();
    let new_keys: Vec<&str> = new_paragraphs
        .iter()
        .map(|&(s, e)| &projected_body[s..e])
        .collect();
    let mut old_key_counts = HashMap::new();
    for key in &old_keys {
        *old_key_counts.entry(key.as_str()).or_insert(0usize) += 1;
    }
    let mut new_key_index = HashMap::new();
    for (index, key) in new_keys.iter().enumerate() {
        new_key_index
            .entry(*key)
            .and_modify(|slot| *slot = None)
            .or_insert(Some(index));
    }
    // Unchanged paragraphs unique in both bodies, by old paragraph index.
    let mut old_anchor = vec![None; old_paragraphs.len()];
    let mut new_anchored = vec![false; new_paragraphs.len()];
    let mut previous = None;
    for (old_index, key) in old_keys.iter().enumerate() {
        if key.trim().is_empty() || old_key_counts.get(key.as_str()) != Some(&1) {
            continue;
        }
        let Some(Some(new_index)) = new_key_index.get(key.as_str()).copied() else {
            continue;
        };
        if previous.is_some_and(|previous| previous >= new_index) {
            return Err(conflict());
        }
        previous = Some(new_index);
        old_anchor[old_index] = Some(new_index);
        new_anchored[new_index] = true;
    }
    // Matched paragraphs before a position: a sentence may not cross one.
    let old_region = |paragraph: usize| old_anchor[..paragraph].iter().flatten().count();
    let new_region = |paragraph: usize| new_anchored[..paragraph].iter().filter(|a| **a).count();

    // (new start, new end, old start, old end, keep checked state)
    let mut matches: Vec<(usize, usize, usize, usize, bool)> = Vec::new();
    for (old_index, new_index) in old_anchor.iter().enumerate() {
        let Some(new_index) = new_index else { continue };
        let (old_start, old_end) = old_paragraphs[old_index];
        if by_occurrence[records_in(old_start, old_end)]
            .iter()
            .any(Option::is_some)
        {
            let (new_start, new_end) = new_paragraphs[*new_index];
            matches.push((new_start, new_end, old_start, old_end, true));
        }
    }

    let sentence_key = |body: &str, unit: &crate::authorship::SentenceUnit| {
        strip_member_citation_range(body, unit.start, unit.end)
            .trim()
            .to_owned()
    };
    let old_units: Vec<_> = crate::authorship::sentence_units(old_body)
        .into_iter()
        .filter(|unit| old_anchor[paragraph_of(&old_paragraphs, unit.start)].is_none())
        .collect();
    let new_units: Vec<_> = crate::authorship::sentence_units(projected_body)
        .into_iter()
        .filter(|unit| !new_anchored[paragraph_of(&new_paragraphs, unit.start)])
        .collect();
    let mut old_counts = HashMap::new();
    for unit in &old_units {
        *old_counts
            .entry(sentence_key(old_body, unit))
            .or_insert(0usize) += 1;
    }
    let mut new_by_key: HashMap<String, Vec<_>> = HashMap::new();
    for unit in &new_units {
        new_by_key
            .entry(sentence_key(projected_body, unit))
            .or_default()
            .push(unit);
    }
    for old_unit in &old_units {
        if !by_occurrence[records_in(old_unit.start, old_unit.end)]
            .iter()
            .any(Option::is_some)
        {
            continue;
        }
        let key = sentence_key(old_body, old_unit);
        let Some(candidates) = new_by_key.get(&key) else {
            // Removed or reworded by the member.
            continue;
        };
        if old_counts.get(&key) != Some(&1) || candidates.len() != 1 {
            return Err(conflict());
        }
        let new_unit = candidates[0];
        if new_unit.text != key && new_unit.text != old_unit.text {
            // The member changed the sentence's own markers.
            continue;
        }
        if old_region(paragraph_of(&old_paragraphs, old_unit.start))
            != new_region(paragraph_of(&new_paragraphs, new_unit.start))
        {
            return Err(conflict());
        }
        matches.push((
            new_unit.start,
            new_unit.end,
            old_unit.start,
            old_unit.end,
            false,
        ));
    }
    matches.sort_unstable();
    if matches.windows(2).any(|pair| pair[0].2 >= pair[1].2) {
        return Err(conflict());
    }

    let new_markers = marker_spans(projected_body);
    let mut restored = String::with_capacity(projected_body.len());
    let mut expected_markers = Vec::new();
    let mut citations = Vec::new();
    let mut cursor = 0;
    let mut consumed_markers = 0;
    let mut occurrence = 0;
    for (new_start, new_end, old_start, old_end, keep_checked) in matches {
        // Count member-supplied marks in the untouched slices as occurrences,
        // without assigning a private target to them.
        occurrence +=
            new_markers.partition_point(|&(start, _)| start < new_start) - consumed_markers;
        let offset = restored.len();
        expected_markers.extend(
            new_markers
                .iter()
                .filter(|&&(start, end)| start >= cursor && end <= new_start)
                .map(|&(start, end)| (offset + start - cursor, offset + end - cursor)),
        );
        restored.push_str(&projected_body[cursor..new_start]);
        let offset = restored.len();
        expected_markers.extend(
            old_markers
                .iter()
                .filter(|&&(start, end)| start >= old_start && end <= old_end)
                .map(|&(start, end)| (offset + start - old_start, offset + end - old_start)),
        );
        restored.push_str(&old_body[old_start..old_end]);
        for record in &by_occurrence[records_in(old_start, old_end)] {
            occurrence += 1;
            let Some(record) = record else { continue };
            let mut citation = (*record).clone();
            let Ok(position) = u32::try_from(occurrence) else {
                return Ok(None);
            };
            citation.occurrence = position;
            if !keep_checked {
                citation.pdf_target = None;
                if citation.scope != "sentence" {
                    citation.status = "unevaluated".into();
                    citation.checked_by = None;
                    citation.words = None;
                    citation.score = 0.0;
                    citation.disproven = false;
                }
            }
            citations.push(citation);
        }
        cursor = new_end;
        consumed_markers = new_markers.partition_point(|&(_, end)| end <= cursor);
    }
    let offset = restored.len();
    expected_markers.extend(
        new_markers
            .iter()
            .filter(|&&(start, end)| start >= cursor && end <= projected_body.len())
            .map(|&(start, end)| (offset + start - cursor, offset + end - cursor)),
    );
    restored.push_str(&projected_body[cursor..]);
    if marker_spans(&restored) != expected_markers {
        return Ok(None);
    }
    Ok(Some((restored, citations)))
}

/// Carry citation records across a body refresh only when the exact sentence
/// unit, including its markers, occurs once in each body. Occurrence numbers
/// are positions in the new body's marker stream; marker numbers alone never
/// establish that a citation still belongs to a sentence.
pub(crate) fn retain_unchanged_sentence_references(
    old_body: &str,
    new_body: &str,
    old_citations: &[PageCitation],
) -> Vec<PageCitation> {
    use std::{collections::HashMap, ops::Range};

    fn unique_unit_markers(
        body: &str,
        markers: &[(usize, usize)],
    ) -> HashMap<String, Option<Range<usize>>> {
        let mut units = HashMap::new();
        for unit in crate::authorship::sentence_units(body) {
            let start = markers.partition_point(|&(start, _)| start < unit.start);
            let end = markers.partition_point(|&(_, end)| end <= unit.end);
            units
                .entry(unit.text)
                .and_modify(|range| *range = None)
                .or_insert(Some(start..end));
        }
        units
    }

    if old_citations.is_empty() {
        return Vec::new();
    }
    let old_markers = marker_spans(old_body);
    // Sparse maps are expected when a prior refresh introduced an unbound
    // marker. Validate the existing records against their actual occurrences.
    let mut old_records = vec![None; old_markers.len()];
    for citation in old_citations {
        let Some(index) = citation
            .occurrence
            .checked_sub(1)
            .map(|value| value as usize)
        else {
            return Vec::new();
        };
        let Some((&(start, end), slot)) = old_markers.get(index).zip(old_records.get_mut(index))
        else {
            return Vec::new();
        };
        if slot.is_some()
            || old_body[start + 1..end - 1].parse::<u32>().ok() != Some(citation.marker)
        {
            return Vec::new();
        }
        *slot = Some(citation);
    }

    let new_markers = marker_spans(new_body);
    let old_units = unique_unit_markers(old_body, &old_markers);
    let new_units = unique_unit_markers(new_body, &new_markers);
    let mut kept = Vec::new();
    for (text, range) in new_units {
        let Some((old, new)) = old_units.get(&text).and_then(Clone::clone).zip(range) else {
            continue;
        };
        for (old, new) in old.zip(new) {
            if let (Some(record), Ok(occurrence)) = (old_records[old], u32::try_from(new + 1)) {
                let mut citation = record.clone();
                citation.occurrence = occurrence;
                // An unchanged sentence can still be in a changed paragraph.
                if citation.scope != "sentence" {
                    citation.status = "unevaluated".into();
                    citation.checked_by = None;
                    citation.words = None;
                    citation.score = 0.0;
                    citation.disproven = false;
                }
                kept.push(citation);
            }
        }
    }
    kept.sort_unstable_by_key(|citation| citation.occurrence);
    kept
}

/// The sentences a citation is judged by, and which of them each marker
/// belongs to. `bare` is the body without its markers; `at` holds where each
/// marker was, in order.
///
/// Chinese and Japanese end a sentence with `。！？` and put no space after it,
/// so [`crate::faithfulness::sentence_spans`] alone reads a whole page as one
/// sentence, and a correct line fails because of what is written around it.
fn cited_sentences(bare: &str, at: &[usize]) -> (Vec<(usize, usize)>, Vec<usize>) {
    let cjk = crate::faithfulness::cjk_sentence_starts(bare);
    let mut spans = Vec::new();
    let mut next = cjk.iter().copied().peekable();
    for (mut start, end) in crate::faithfulness::sentence_spans(bare) {
        while let Some(cut) = next.next_if(|&cut| cut < end) {
            if cut > start {
                spans.push((start, cut));
                start = cut;
            }
        }
        spans.push((start, end));
    }
    let is_cjk_start = |index: usize| {
        spans
            .get(index)
            .is_some_and(|span| cjk.binary_search(&span.0).is_ok())
    };
    let owners = at
        .iter()
        .map(|&at| {
            let index = spans.iter().rposition(|span| span.0 <= at).unwrap_or(0);
            // What stands between the last word or full stop and the marker.
            let gap = bare[..at]
                .trim_end_matches(|c: char| !c.is_alphanumeric() && !"。！？".contains(c))
                .len();
            let ahead = spans.get(index + 1).map_or("", |next| &bare[at..next.0]);
            let line = bare[..at].rfind('\n').map_or(0, |newline| newline + 1);
            let item = bare[line..at].trim().strip_suffix(['.', ')']);
            if bare.contains(['。', '！', '？'])
                && item.is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
                && ahead.trim().is_empty()
                && !ahead.contains('\n')
            {
                // `1. [1] 第一句`: the item's number is not a sentence.
                (index + 1).min(spans.len() - 1)
            } else if bare[gap..at].contains('\n') {
                // `[2] 第二句` on a line of its own cites what follows it,
                // though the cut falls after the space.
                let opens_next =
                    is_cjk_start(index + 1) && ahead.trim().is_empty() && !ahead.contains('\n');
                index + usize::from(opens_next)
            } else {
                // `第一句。[1]第二句` and `**第一句。**[1]第二句`: the marker
                // stands at or just inside the second sentence, before any
                // word of it, and cites the first.
                index - usize::from(index > 0 && is_cjk_start(index) && gap <= spans[index].0)
            }
        })
        .collect();
    (spans, owners)
}

/// Exact occurrence groups used by process_citation_output's union check.
/// An incomplete or mismatched map cannot prove any independent claim safe.
pub(crate) fn citation_claim_groups(
    body: &str,
    citations: &[PageCitation],
) -> Option<Vec<Vec<u32>>> {
    let mut bare = String::new();
    let mut markers = Vec::new();
    let mut end = 0;
    for (start, stop) in marker_spans(body) {
        bare.push_str(&body[end..start]);
        markers.push((body[start + 1..stop - 1].parse::<u32>().ok()?, bare.len()));
        end = stop;
    }
    bare.push_str(&body[end..]);
    if markers.len() != citations.len() {
        return None;
    }
    let at = markers.iter().map(|&(_, at)| at).collect::<Vec<_>>();
    let (_, owners) = cited_sentences(&bare, &at);
    let mut groups: Vec<Vec<u32>> = Vec::new();
    let mut previous = None;
    for (index, ((marker, _), span)) in markers.into_iter().zip(owners.iter().copied()).enumerate()
    {
        let occurrence = u32::try_from(index + 1).ok()?;
        if citations
            .iter()
            .filter(|c| c.occurrence == occurrence && c.marker == marker)
            .count()
            != 1
        {
            return None;
        }
        if previous != Some(span) {
            groups.push(Vec::new());
            previous = Some(span);
        }
        groups.last_mut()?.push(occurrence);
    }
    // A page checked before `。！？` ended a sentence was judged across them,
    // so a source could pass there only with help from one that now belongs to
    // another sentence. Such a verdict is no proof for its own sentence.
    let mut across =
        std::collections::BTreeMap::<usize, (std::collections::BTreeSet<usize>, bool)>::new();
    let ascii = crate::faithfulness::sentence_spans(&bare);
    for (index, (&at, &owner)) in at.iter().zip(&owners).enumerate() {
        let span = ascii.iter().rposition(|span| span.0 <= at).unwrap_or(0);
        let entry = across.entry(span).or_default();
        entry.0.insert(owner);
        entry.1 |= citations.iter().any(|c| {
            c.occurrence as usize == index + 1
                && !(c.status == "verified" && c.checked_by.is_some())
                && c.shares_words()
                && c.score < 0.5
        });
    }
    if across
        .values()
        .any(|(owners, leaned)| owners.len() > 1 && *leaned)
    {
        return None;
    }
    Some(groups)
}

/// Preserve unambiguous navigable references after a human edit, without
/// treating the edited text as verified. Unknown markers fail closed.
pub(crate) fn retain_unchanged_manual_references(
    old_body: &str,
    new_body: &str,
    old_citations: &[PageCitation],
) -> Option<Vec<PageCitation>> {
    use std::collections::HashMap;

    fn marker(raw: &str) -> Option<u32> {
        let n = raw
            .strip_prefix('[')?
            .strip_suffix(']')?
            .parse::<u32>()
            .ok()?;
        (n != 0 && raw == format!("[{n}]")).then_some(n)
    }
    let old_markers = marker_spans(old_body);
    if old_markers.is_empty() || old_markers.len() != old_citations.len() {
        return None;
    }
    let mut occurrences = HashMap::new();
    let mut targets: HashMap<u32, Option<&PageCitation>> = HashMap::new();
    for citation in old_citations {
        if citation.locator.trim().is_empty()
            || !matches!(
                citation.source_kind.as_str(),
                "memory" | "external_file" | "external_url" | "authored"
            )
            || citation.cited_version.is_none()
            || citation
                .cited_digest
                .as_ref()
                .is_none_or(|digest| digest.trim().is_empty())
            || occurrences.insert(citation.occurrence, citation).is_some()
        {
            return None;
        }
        let target = targets.entry(citation.marker).or_insert(Some(citation));
        if let Some(previous) = *target {
            if (
                previous.source_kind.as_str(),
                previous.locator.as_str(),
                previous.cited_version,
                &previous.cited_digest,
                previous.historical,
            ) != (
                citation.source_kind.as_str(),
                citation.locator.as_str(),
                citation.cited_version,
                &citation.cited_digest,
                citation.historical,
            ) {
                *target = None;
            }
        }
    }
    for (index, found) in old_markers.iter().enumerate() {
        let citation = occurrences.get(&u32::try_from(index + 1).ok()?)?;
        if marker(&old_body[found.0..found.1])? != citation.marker {
            return None;
        }
    }

    // Exact unique paragraphs are the only safe basis for carrying a PDF region.
    let mut old_paragraphs: HashMap<&str, Vec<(usize, Vec<(usize, usize)>)>> = HashMap::new();
    let mut offset = 0usize;
    for paragraph in RE_PARAGRAPH_BREAK.split(old_body) {
        let start = paragraph.as_ptr() as usize - old_body.as_ptr() as usize;
        let spans: Vec<_> = old_markers
            .iter()
            .filter(|&&(at, _)| (start..start + paragraph.len()).contains(&at))
            .map(|&(a, b)| (a - start, b - start))
            .collect();
        offset += spans.len();
        old_paragraphs
            .entry(paragraph)
            .or_default()
            .push((offset - spans.len(), spans));
    }
    let mut new_counts = HashMap::new();
    for paragraph in RE_PARAGRAPH_BREAK.split(new_body) {
        *new_counts.entry(paragraph).or_insert(0usize) += 1;
    }
    // A corrected sentence shares its number with the ones that still cite the
    // decision it replaced. Such a number is told apart by the words before it,
    // or by its place when it is the only one the edit reworded.
    let old_words: Vec<&str> = words_before_markers(old_body).collect();
    let new_words: Vec<&str> = words_before_markers(new_body).collect();
    let new_numbers = marker_numbers(new_body);
    let by_words = |index: usize| {
        let (words, number) = (*new_words.get(index)?, *new_numbers.get(index)?);
        // Two that read the same now: nothing says which is which.
        let twice = new_words.iter().zip(&new_numbers);
        let twice = twice.filter(|&(w, n)| (*w, *n) == (words, number)).count() > 1;
        let mut same = (0..old_words.len()).filter(|&at| {
            !twice
                && !words.is_empty()
                && old_words[at] == words
                && old_body[old_markers[at].0..old_markers[at].1] == format!("[{number}]")
        });
        same.next().filter(|_| same.next().is_none())
    };
    let same_places = marker_numbers(old_body) == new_numbers
        && (0..new_words.len()).all(|index| by_words(index).is_none_or(|at| at == index));
    let shared = |index: usize, number: u32| {
        let mut sources = old_citations.iter().filter(|c| c.marker == number);
        let first = sources.next()?;
        if sources.all(|c| c.locator == first.locator) {
            return None;
        }
        let only_one = || {
            let mut same = (0..new_numbers.len()).filter(|&at| new_numbers[at] == number);
            same_places && same.all(|at| at == index || by_words(at).is_some())
        };
        let at = by_words(index).or_else(|| only_one().then_some(index))?;
        occurrences.get(&u32::try_from(at + 1).ok()?).copied()
    };
    let mut retained = Vec::new();
    let new_spans = marker_spans(new_body);
    for paragraph in RE_PARAGRAPH_BREAK.split(new_body) {
        let start = paragraph.as_ptr() as usize - new_body.as_ptr() as usize;
        let relative: Vec<_> = new_spans
            .iter()
            .filter(|&&(at, _)| (start..start + paragraph.len()).contains(&at))
            .map(|&(a, b)| (a - start, b - start))
            .collect();
        let exact = old_paragraphs
            .get(paragraph)
            .filter(|v| v.len() == 1 && new_counts[paragraph] == 1 && v[0].1 == relative)
            .map(|v| v[0].0);
        for (local, &(at, end)) in new_spans
            .iter()
            .filter(|&&(at, _)| (start..start + paragraph.len()).contains(&at))
            .enumerate()
        {
            let number = marker(&new_body[at..end])?;
            let original = exact.and_then(|start| {
                occurrences
                    .get(&u32::try_from(start + local + 1).ok()?)
                    .copied()
            });
            let mut citation = match original {
                Some(citation) => citation.clone(),
                None => match targets.get(&number)? {
                    Some(citation) => (*citation).clone(),
                    None => shared(retained.len(), number)?.clone(),
                },
            };
            if original.is_none() {
                citation.pdf_target = None;
            }
            citation.occurrence = u32::try_from(retained.len() + 1).ok()?;
            citation.status = "unevaluated".into();
            citation.checked_by = None;
            citation.words = None;
            citation.score = 0.0;
            citation.disproven = false;
            retained.push(citation);
        }
    }
    (!retained.is_empty()).then_some(retained)
}

/// Remove every `[N]` marker from body prose, collapsing the resulting
/// doubled whitespace.
pub fn strip_markers(body: &str) -> String {
    strip_markers_in(body, 0, body.len())
}

/// Strip marks in a slice while interpreting code in the whole body.
pub(crate) fn strip_markers_in(body: &str, start: usize, end: usize) -> String {
    let code = code_ranges(body);
    let markers = marker_spans(body);
    // Collapse spaces only outside original code ranges, including on slices
    // cut from inside a fenced block.
    let mut clean = String::new();
    let mut cursor = start;
    for (range, _) in code.iter().filter(|(r, _)| r.start < end && r.end > start) {
        let a = range.start.max(start);
        let b = range.end.min(end);
        if a > cursor {
            let mut prose = body[cursor..a].to_string();
            for &(m, n) in markers
                .iter()
                .rev()
                .filter(|&&(m, n)| m >= cursor && n <= a)
            {
                prose.replace_range(m - cursor..n - cursor, "");
            }
            clean.push_str(&RE_DOUBLE_SPACE.replace_all(&prose, " "));
        }
        if b > cursor {
            clean.push_str(&body[a.max(cursor)..b]);
        }
        cursor = cursor.max(b);
    }
    if cursor < end {
        let mut prose = body[cursor..end].to_string();
        for &(m, n) in markers
            .iter()
            .rev()
            .filter(|&&(m, n)| m >= cursor && n <= end)
        {
            prose.replace_range(m - cursor..n - cursor, "");
        }
        clean.push_str(&RE_DOUBLE_SPACE.replace_all(&prose, " "));
    }
    let starts_in_code = code.iter().any(|(r, _)| r.start <= start && start < r.end);
    let ends_in_code = code.iter().any(|(r, _)| r.start < end && end <= r.end);
    if !starts_in_code {
        clean = clean.trim_start().to_string();
    }
    if !ends_in_code {
        clean.truncate(clean.trim_end().len());
    }
    clean
}

/// Per-body citation counts.
pub struct CitationStats {
    pub verified: usize,
    pub unverified: usize,
    pub stripped: usize,
}

impl CitationStats {
    pub(crate) fn insufficient_support(&self) -> bool {
        self.verified == 0 || self.unverified > self.verified
    }

    /// Whether the body cited anything at all.
    pub fn cited_any(&self) -> bool {
        self.verified + self.unverified + self.stripped > 0
    }

    pub fn summary(&self) -> String {
        format!(
            "{} verified, {} unverified, {} stripped",
            self.verified, self.unverified, self.stripped
        )
    }
}

/// Bidirectional lexical support between a claim span and source text: the
/// max of (a) fraction of the SPAN's content tokens found in the source —
/// right direction for terse claims — and (b) fraction of the SOURCE's
/// content tokens found in the span — right direction for verbose synthesis,
/// where elaboration vocabulary dilutes direction (a) below the floor on
/// clearly-supported paragraphs (live smoke 2026-07-03: true claims at
/// 0.11-0.44 one run, 0.65-0.71 the next, purely on output verbosity).
/// A claim citing an unrelated source fails BOTH directions. Uses the shared
/// `faithfulness::overlap_fraction` scorer in both directions — the bench
/// itself is untouched.
fn bidirectional_support(span: &str, source: &str) -> f64 {
    // A marker after a sentence can map to a punctuation-only span. Do not
    // accept vacuous overlap; let the enclosing paragraph supply evidence.
    if !span.chars().any(char::is_alphanumeric) || !source.chars().any(char::is_alphanumeric) {
        return 0.0;
    }
    crate::faithfulness::overlap_fraction(span, source)
        .max(crate::faithfulness::overlap_fraction(source, span))
}

/// Locator to (logical memory ID, eligible rows). Aliases share a passage budget.
pub(crate) type MemoryChunks = std::collections::HashMap<String, (String, Vec<String>)>;

/// Only the exact logical memory has siblings. An explicit row locator stays
/// on that row. These texts never enter the model prompt or the saved record.
pub(crate) fn take_memory_chunks(
    sources: &mut [Option<crate::db::CitationSource>],
) -> MemoryChunks {
    sources
        .iter_mut()
        .flatten()
        .filter(|s| !s.memory_chunks.is_empty())
        .map(|s| {
            (
                s.snapshot.locator.clone(),
                (
                    s.snapshot.source_id.clone(),
                    std::mem::take(&mut s.memory_chunks),
                ),
            )
        })
        .collect()
}

/// Whether these sources together support the sentence: what
/// [`claim_support`] says first, without weighing each source against all the
/// others.
pub(crate) fn supported(sentence: &str, sources: &[&NumberedSource]) -> bool {
    bounded_support(sentence, sources, &MemoryChunks::default()) >= 0.5
}

/// Recheck one claim against its cited sources' current text, with the same
/// two tiers and floor [`process_citation_output`] uses: the sentence first,
/// then its paragraph. Returns whether the union supports it, the scope that
/// decided, and each source's audit score at that scope.
pub(crate) fn claim_support(
    sentence: &str,
    paragraph: &str,
    sources: &[NumberedSource],
    chunks: &MemoryChunks,
) -> (bool, &'static str, Vec<f64>, Vec<bool>) {
    let refs = sources.iter().collect::<Vec<_>>();
    let (verified, scope, claim) = if bounded_support(sentence, &refs, chunks) >= 0.5 {
        (true, "sentence", sentence)
    } else {
        (
            bounded_support(paragraph, &refs, chunks) >= 0.5,
            "paragraph",
            paragraph,
        )
    };
    let records = record_support(claim, &refs, verified, chunks);
    (
        verified,
        scope,
        records.iter().map(|(score, _)| *score).collect(),
        records.iter().map(|(_, ok)| *ok).collect(),
    )
}

/// Each cited source's own audit score at the deciding scope, and whether
/// that source itself supports the claim. A claim the sources support
/// together still marks a source unsupported when it adds nothing: it
/// neither supports the claim alone nor is needed by the others to reach
/// the floor. One strong source no longer lends its "verified" to a weak
/// neighbour cited in the same sentence.
fn record_support(
    claim: &str,
    sources: &[&NumberedSource],
    union_verified: bool,
    chunks: &MemoryChunks,
) -> Vec<(f64, bool)> {
    sources
        .iter()
        .map(|source| {
            let score = bounded_support(claim, &[source], chunks);
            if !union_verified {
                return (score, false);
            }
            if score >= 0.5 {
                return (score, true);
            }
            let others = sources
                .iter()
                .filter(|other| other.locator != source.locator)
                .copied()
                .collect::<Vec<_>>();
            let needed = others.is_empty() || bounded_support(claim, &others, chunks) < 0.5;
            (score, needed)
        })
        .collect()
}

/// Select one contiguous, overlapping evidence window. The final window is
/// filled backwards to avoid a tiny tail inflating reverse lexical overlap.
pub(crate) fn evidence_window<'a>(
    claim: &str,
    parts: impl IntoIterator<Item = &'a str>,
    cap: usize,
) -> String {
    // Same matching as overlap_fraction (whole words, CJK pieces anywhere),
    // compiled once per claim instead of once per token per candidate window.
    let matchers = crate::faithfulness::content_tokens(claim)
        .into_iter()
        .map(|token| {
            let pattern = if crate::faithfulness::is_cjk_piece(&token) {
                regex::escape(&token)
            } else {
                format!(r"\b{}\b", regex::escape(&token))
            };
            (token, Regex::new(&pattern).ok())
        })
        .collect::<Vec<_>>();
    let mut best = String::new();
    let mut best_score = -1.0;
    // Adjacent stored chunks can overlap. Never piece together a claim from
    // separate rows, even when both rows would fit in one small window.
    for part in parts {
        let chars: Vec<char> = part.chars().collect();
        let last = chars.len().saturating_sub(cap);
        for start in (0..last).step_by(cap / 2).chain(std::iter::once(last)) {
            let window: String = chars[start..(start + cap).min(chars.len())]
                .iter()
                .collect();
            let lowered = window.to_ascii_lowercase();
            let score = if matchers.is_empty() {
                1.0
            } else {
                let cjk = crate::faithfulness::is_cjk_piece(&lowered);
                matchers
                    .iter()
                    .filter(|(token, matcher)| match matcher {
                        Some(re) if !cjk => re.is_match(&lowered),
                        _ => crate::faithfulness::token_found(token, &lowered),
                    })
                    .count() as f64
                    / matchers.len() as f64
            };
            if score > best_score {
                best = window;
                best_score = score;
            }
        }
    }
    best
}

fn bounded_support(claim: &str, sources: &[&NumberedSource], chunks: &MemoryChunks) -> f64 {
    let mut memories = std::collections::BTreeMap::<&str, Vec<&str>>::new();
    let mut windows = Vec::new();
    let mut long_document = false;
    for source in sources {
        if let Some((id, rows)) = chunks.get(&source.locator) {
            // A logical locator and its row aliases still describe one source.
            memories
                .entry(id)
                .or_default()
                .extend(rows.iter().map(String::as_str));
        } else if matches!(
            source.source_kind.as_str(),
            "external_file" | "external_url"
        ) && source.text.chars().nth(SOURCE_TEXT_CAP).is_some()
        {
            long_document = true;
            windows.push(evidence_window(
                claim,
                [source.text.as_str()],
                SOURCE_TEXT_CAP,
            ));
        } else {
            windows.push(source.text.clone());
        }
    }
    if memories.is_empty() && !long_document {
        return bidirectional_support(claim, &windows.join("\n"));
    }
    if !claim.chars().any(char::is_alphanumeric) {
        return 0.0;
    }
    let mut short_support = 0.0_f64;
    if !memories.is_empty() {
        if crate::faithfulness::content_tokens(claim).is_empty() {
            return 0.0;
        }
        // A long neighbour must not invalidate the independently sufficient
        // source-to-claim coverage of an ordinary short note.
        for source in sources {
            if source.source_kind == "memory"
                && !chunks.contains_key(&source.locator)
                && !crate::faithfulness::content_tokens(&source.text).is_empty()
            {
                short_support = short_support.max(bidirectional_support(claim, &source.text));
            }
        }
        for rows in memories.into_values() {
            windows.push(evidence_window(claim, rows, SOURCE_TEXT_CAP));
        }
    }
    short_support.max(crate::faithfulness::overlap_fraction(
        claim,
        &windows.join("\n"),
    ))
}

/// The stretches of `body` that are code. Brackets there are part of the code:
/// `ports = [80, 443]` is no list of sources. The boolean is true for a
/// block and false for inline code.
pub(crate) fn code_ranges(body: &str) -> Vec<(std::ops::Range<usize>, bool)> {
    use pulldown_cmark::{Event, Options, Parser, Tag};
    Parser::new_ext(body, Options::ENABLE_TABLES)
        .into_offset_iter()
        .filter_map(|(event, range)| match event {
            Event::Code(_) => Some((range, false)),
            Event::Start(Tag::CodeBlock(_)) => Some((range, true)),
            _ => None,
        })
        .collect()
}

/// `body` with each match of `marker` outside code replaced.
fn replace_outside_code(
    body: &str,
    marker: &Regex,
    mut replace: impl FnMut(&regex::Captures) -> String,
) -> String {
    if !marker.is_match(body) {
        return body.to_string();
    }
    let code = code_ranges(body);
    marker
        .replace_all(body, |caps: &regex::Captures| {
            let at = caps.get(0).expect("group 0 always present");
            if code.iter().any(|(range, _)| range.contains(&at.start())) {
                at.as_str().to_string()
            } else {
                replace(caps)
            }
        })
        .into_owned()
}

/// Normalize raw LLM marker output: `[ 1 ]` -> `[1]`, `[1,3]` -> `[1][3]`.
/// Code stays as it is.
pub(crate) fn normalize_markers(body: &str) -> String {
    // A mark appended to a closing fence makes Markdown treat the fence as
    // unclosed. Remove it before interpreting the following prose.
    let mut body = body.to_string();
    let candidates: Vec<_> = RE_FENCE_MARK
        .captures_iter(&body)
        .map(|c| (c.get(0).unwrap().start(), c.get(1).unwrap().range()))
        .collect();
    let mut removed = 0;
    for (line, mark) in candidates {
        let line = line - removed;
        let mark = mark.start - removed..mark.end - removed;
        if !code_ranges(&body)
            .iter()
            .any(|(r, block)| *block && r.start < line && r.contains(&mark.start))
        {
            continue;
        }
        let mut clean = body.clone();
        clean.replace_range(mark.clone(), "");
        let line_end = clean[line..]
            .find('\n')
            .map_or(clean.len(), |n| line + n + 1);
        if code_ranges(&clean)
            .iter()
            .any(|(r, block)| *block && r.start < line && r.end == line_end)
        {
            removed += mark.len();
            body = clean;
        }
    }
    let normalized =
        replace_outside_code(&body, &RE_SPACED_MARKER, |caps| format!("[{}]", &caps[1]));
    replace_outside_code(&normalized, &RE_COMMA_MARKER, |caps| {
        caps[1]
            .split(',')
            .map(|n| format!("[{}]", n.trim()))
            .collect()
    })
}

/// Strip out-of-range markers (index 0 or > sources.len()), counting each
/// removal into `stripped`. Returns the cleaned body, leaving code untouched.
fn strip_out_of_range(body: &str, num_sources: usize, stripped: &mut usize) -> String {
    let mut out = String::with_capacity(body.len());
    let mut last_end = 0;
    for (start, end) in marker_spans(body) {
        let n: usize = body[start + 1..end - 1].parse().unwrap_or(0);
        out.push_str(&body[last_end..start]);
        if n >= 1 && n <= num_sources {
            out.push_str(&body[start..end]);
        } else {
            *stripped += 1;
        }
        last_end = end;
    }
    out.push_str(&body[last_end..]);
    out
}

/// Normalize and remove out-of-range prose markers.
fn clean_markers(body: &str, num_sources: usize, stripped: &mut usize) -> String {
    strip_out_of_range(&normalize_markers(body), num_sources, stripped)
}

/// Normalize markers, strip out-of-range ones, then score every remaining
/// marker occurrence per sentence against the union of its claim's cited
/// sources. Returns the (possibly marker-stripped) body, the per-occurrence
/// citation records in body order, and aggregate stats.
///
/// Sentence boundaries are computed on a marker-free "bare" copy of the
/// body: `faithfulness::sentence_spans` requires the terminal punctuation to
/// be directly followed by whitespace, but a marker sits between them
/// (`"claim.[1] Next"`).
/// Removing the marker restores that adjacency (`"claim. Next"`) while each
/// marker's removal position (recorded before it is dropped) still tells us
/// which sentence it belonged to.
pub fn process_citation_output(
    body: &str,
    sources: &[NumberedSource],
) -> (String, Vec<PageCitation>, CitationStats) {
    process_with_chunks(body, sources, &MemoryChunks::new())
}

fn process_with_chunks(
    body: &str,
    sources: &[NumberedSource],
    chunks: &MemoryChunks,
) -> (String, Vec<PageCitation>, CitationStats) {
    let mut stripped = 0usize;
    let clean_body = clean_markers(body, sources.len(), &mut stripped);

    let mut bare_body = String::with_capacity(clean_body.len());
    let mut marker_positions: Vec<(u32, usize)> = Vec::new();
    let mut last_end = 0;
    for (start, end) in marker_spans(&clean_body) {
        let n: u32 = clean_body[start + 1..end - 1].parse().unwrap_or(0);
        bare_body.push_str(&clean_body[last_end..start]);
        marker_positions.push((n, bare_body.len()));
        last_end = end;
    }
    bare_body.push_str(&clean_body[last_end..]);

    let at = marker_positions
        .iter()
        .map(|&(_, at)| at)
        .collect::<Vec<_>>();
    let (spans, owners) = cited_sentences(&bare_body, &at);

    // Paragraph spans (blank-line delimited) for the fallback scope: small
    // on-device models attach markers to a paragraph's closing elaboration
    // sentence rather than the fact sentence, so a sentence-only check badges
    // true claims (live smoke 2026-07-03: 2/3 supported claims scored 0.0).
    // A claim that fails at sentence scope retries against its enclosing
    // paragraph; the record's `scope` field keeps the weaker guarantee visible.
    let mut para_spans: Vec<(usize, usize)> = Vec::new();
    let mut pprev = 0;
    for m in RE_PARAGRAPH_BREAK.find_iter(&bare_body) {
        para_spans.push((pprev, m.start()));
        pprev = m.end();
    }
    para_spans.push((pprev, bare_body.len()));

    let mut citations = Vec::new();
    let mut occurrence = 0u32;
    let mut verified = 0usize;
    let mut unverified = 0usize;

    let mut i = 0;
    while i < marker_positions.len() {
        let span_idx = owners[i];
        let mut group = vec![marker_positions[i]];
        let mut j = i + 1;
        while j < marker_positions.len() {
            if owners[j] != span_idx {
                break;
            }
            group.push(marker_positions[j]);
            j += 1;
        }

        let (span_start, span_end) = spans[span_idx];
        let sentence = bare_body[span_start..span_end].trim();
        let claim_sources = group
            .iter()
            .filter_map(|&(n, _)| sources.get((n - 1) as usize))
            .collect::<Vec<_>>();
        // Tier 1: the marker's own sentence. Tier 2 (fallback): the
        // enclosing paragraph — see the para_spans comment above.
        let marker_pos = group[0].1;
        let sentence_verified = bounded_support(sentence, &claim_sources, chunks) >= 0.5;
        let (claim_verified, scope, claim_text) = if sentence_verified {
            (true, "sentence", sentence)
        } else {
            let (p_start, p_end) = para_spans
                .iter()
                .rev()
                .find(|p| p.0 <= marker_pos)
                .copied()
                .unwrap_or((0, bare_body.len()));
            let paragraph = bare_body[p_start..p_end].trim();
            let para_verified = bounded_support(paragraph, &claim_sources, chunks) >= 0.5;
            (para_verified, "paragraph", paragraph)
        };
        let records = record_support(claim_text, &claim_sources, claim_verified, chunks);
        let mut record = records.iter();

        for &(n, _) in &group {
            occurrence += 1;
            if let Some(src) = sources.get((n - 1) as usize) {
                // Audit score at the scope that decided the status, and this
                // source's own verdict: the group's verdict is not copied
                // onto a source that does not support the claim.
                let (score, record_verified) = record.next().copied().unwrap_or((0.0, false));
                if record_verified {
                    verified += 1;
                } else {
                    unverified += 1;
                }
                citations.push(PageCitation {
                    occurrence,
                    marker: n,
                    source_kind: src.source_kind.clone(),
                    locator: src.locator.clone(),
                    score,
                    status: if record_verified {
                        "verified"
                    } else {
                        "unverified"
                    }
                    .to_string(),
                    scope: scope.to_string(),
                    // Stamped with the source's version and text digest
                    // where the citations are stored, in the same
                    // transaction as the body they belong to
                    // (`MemoryDB::stamp_cited_versions`).
                    cited_version: None,
                    cited_digest: None,
                    disproven: false,
                    checked_by: None,
                    words: None,
                    historical: false,
                    pdf_target: None,
                });
            }
        }

        i = j;
    }

    (
        clean_body,
        citations,
        CitationStats {
            verified,
            unverified,
            stripped,
        },
    )
}

/// Max legacy pages annotated per sweep tick.
const BACKFILL_BATCH_SIZE: usize = 5;
/// Consecutive failed annotation calls before a page is poison-pilled
/// (`citations = '[]'`, changelog notes the giveup).
const MAX_ANNOTATE_ATTEMPTS: i64 = 3;
/// Changelog cap, matching `post_write.rs`'s `DEFAULT_CHANGELOG_CAP`.
const CHANGELOG_CAP: usize = 20;

/// `app_metadata` key tracking consecutive failed annotation calls for a
/// page — exactly ONE row per page, ever. Which Page generation the stored
/// count belongs to is encoded in the VALUE (`attempt_generation`), not the
/// key, so this can be looked up and cleaned up with a single row instead
/// of accumulating one dead key per generation forever.
pub(crate) fn attempt_key(page_id: &str) -> String {
    format!("citation_backfill_attempts:{page_id}")
}

/// The value prefix a stored attempt count must start with to belong to
/// this exact Page generation. Keyed on BOTH `version` and
/// `source_revision`: a source attach (`link_page_source`) bumps only
/// `source_revision`, leaving `version` unchanged, so matching on `version`
/// alone would let failed attempts against the OLD evidence set carry over
/// and poison-pill a page that has since gained fresh, never-tried
/// evidence. Keyed on the page `incarnation` too: a page deleted and
/// re-created under the same id restarts both counters, so without it the
/// old row's failures would count toward poison-pilling the new one.
fn attempt_generation(incarnation: &str, page_version: i64, source_revision: i64) -> String {
    format!("i{incarnation}:v{page_version}:s{source_revision}:")
}

/// Parse the attempt count out of a stored `app_metadata` value, but only
/// when it was recorded against `generation` — a value from a different
/// (older or newer) generation is stale for this read and counts as zero,
/// exactly as if no row existed yet.
fn parse_attempts(value: &str, generation: &str) -> i64 {
    value
        .strip_prefix(generation)
        .and_then(|rest| rest.parse::<i64>().ok())
        .unwrap_or(0)
}

/// Collapse all whitespace runs to a single space and trim. Used by the
/// annotate-only guard to compare the model output against the input body
/// independent of incidental whitespace reflow.
/// The page's own text with the model's `[n]` markers placed where the
/// model put them: after the same visible character, with a space before the
/// marker when the model wrote one. Every space, line break and paragraph
/// break comes from `original`; markers already in `original` are dropped.
/// `None` when the visible characters (everything but whitespace and
/// markers) of the two texts differ.
fn transplant_markers(original: &str, annotated: &str) -> Option<String> {
    let mut base = original.to_string();
    for (start, end) in marker_spans(original).into_iter().rev() {
        base.replace_range(start..end, "");
    }
    let annotated = normalize_markers(annotated);
    let mut out = String::with_capacity(base.len() + annotated.len() / 8);
    let mut rest = base.as_str();
    let mut last = 0;
    let mut pieces: Vec<(&str, Option<&str>)> = Vec::new();
    for (start, end) in marker_spans(&annotated) {
        pieces.push((&annotated[last..start], Some(&annotated[start..end])));
        last = end;
    }
    pieces.push((&annotated[last..], None));
    for (text, marker) in pieces {
        for c in text.chars().filter(|c| !c.is_whitespace()) {
            let skipped = rest.len() - rest.trim_start().len();
            out.push_str(&rest[..skipped]);
            rest = &rest[skipped..];
            let next = rest.chars().next()?;
            if next != c {
                return None;
            }
            out.push(next);
            rest = &rest[next.len_utf8()..];
        }
        if let Some(marker) = marker {
            if text.ends_with(char::is_whitespace) && !out.ends_with(char::is_whitespace) {
                out.push(' ');
            }
            out.push_str(marker);
        }
    }
    if !rest.trim().is_empty() {
        return None;
    }
    out.push_str(rest);
    Some(out)
}

fn normalize_ws(s: &str) -> String {
    RE_WHITESPACE.replace_all(s.trim(), " ").to_string()
}

/// Build a changelog entry for the annotate-only sweep and append it to the
/// page's existing changelog (best-effort: a read/parse failure falls back to
/// a single-entry array rather than losing the write).
async fn build_backfill_changelog(
    db: &MemoryDB,
    page_id: &str,
    version: i64,
    citations_summary: &str,
) -> String {
    let entry = serde_json::json!({
        "version": version,
        "at": chrono::Utc::now().timestamp(),
        "edited_by": "citation_backfill",
        "citations_summary": citations_summary,
    });
    let existing = db
        .get_page_changelog(page_id)
        .await
        .unwrap_or_else(|_| "[]".to_string());
    crate::db::append_changelog_entry(&existing, entry, CHANGELOG_CAP)
        .unwrap_or_else(|_| "[]".to_string())
}

/// Record a failed annotate attempt (provider error, guard rejection, or zero
/// markers) against the page's attempt counter. On the 3rd consecutive failure,
/// poison-pills the page (`citations = '[]'`, changelog notes the giveup with
/// `giveup_reason`) and clears the counter; otherwise bumps it.
async fn record_annotate_failure(
    db: &MemoryDB,
    page_id: &str,
    incarnation: &str,
    page_version: i64,
    expected_source_revision: i64,
    giveup_reason: &str,
) -> Result<(), WenlanError> {
    let key = attempt_key(page_id);
    let generation = attempt_generation(incarnation, page_version, expected_source_revision);
    let attempts = db
        .get_app_metadata(&key)
        .await?
        .map(|v| parse_attempts(&v, &generation))
        .unwrap_or(0)
        + 1;
    if attempts >= MAX_ANNOTATE_ATTEMPTS {
        let changelog = build_backfill_changelog(db, page_id, page_version, giveup_reason).await;
        let landed = db
            .set_page_citations_with_changelog_at_version(
                page_id,
                Some("[]"),
                &changelog,
                page_version,
                expected_source_revision,
                incarnation,
            )
            .await?;
        if landed {
            // Terminal write: `citations` is now poison-pilled to `[]` for
            // this generation, so no future write will ever key on it
            // again. Delete the counter only because our own write landed —
            // a rejected CAS means the generation already moved on, and the
            // stale value left behind will read as zero attempts against
            // whatever generation comes next (`parse_attempts`), so leaving
            // it is harmless while deleting it unconditionally here could
            // race a re-arm's own counter (see the helper's doc comment).
            let _ = db
                .delete_app_metadata_if_value_starts_with(&key, &generation)
                .await;
        }
    } else {
        let _ = db
            .set_app_metadata(&key, &format!("{generation}{attempts}"))
            .await;
        log::info!(
            "[citation_backfill] page {page_id} annotate attempt failed (attempt {attempts})"
        );
    }
    Ok(())
}

/// Annotate-only backfill sweep: pick up to `BACKFILL_BATCH_SIZE` active pages
/// with `citations IS NULL`, insert `[N]` markers against their source
/// evidence, and save. A deterministic prose guard (marker-stripped output
/// must whitespace-normalize-equal the input body) rejects any output that
/// rewrites text; 3 consecutive rejections poison-pill the page to
/// `citations = '[]'` so the sweep doesn't retry it forever (it regains
/// citations naturally at its next growth re-distill).
/// Token estimate for budgeting an annotate request: one token per three
/// UTF-8 bytes, the same rule page refresh uses. It over-counts English and
/// Chinese text for the Qwen and Gemma tokenizers, so a request it accepts
/// fits.
fn estimate_annotate_tokens(text: &str) -> usize {
    text.len().div_ceil(3)
}

/// Bytes each numbered source adds besides its text (`[n] ` and the blank
/// line between sources).
const ANNOTATE_SOURCE_OVERHEAD_BYTES: usize = 8;

/// The token budget of one annotate request, or `None` when the page cannot
/// be annotated by this model at all.
///
/// The answer is the whole page again with `[n]` markers added, so the reply
/// needs about as many tokens as the page plus room for the markers. On a
/// local model the instructions, the page, the sources and that reply share
/// one fixed context window. Before this check, a page with hundreds of
/// sources sent a 37k-token prompt into a 6k window: the engine dropped the
/// middle and the model returned nothing (16 empty replies in one heat test,
/// 2026-11-04), each one spending a full model turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AnnotateBudget {
    /// Output tokens to ask for.
    max_output_tokens: u32,
    /// Bytes of numbered-source block that still fit.
    source_bytes: usize,
}

fn annotate_budget(
    llm: &dyn LlmProvider,
    system_prompt: &str,
    body: &str,
) -> Option<AnnotateBudget> {
    let body_tokens = estimate_annotate_tokens(body);
    let output_tokens = body_tokens + body_tokens / 4 + 128;
    let fixed_input = estimate_annotate_tokens(system_prompt) + body_tokens + 64;
    let source_tokens = if llm.backend() == crate::llm_provider::LlmBackend::OnDevice {
        let window = llm.context_size() as usize;
        window
            .checked_sub(output_tokens)?
            .min(llm.synthesis_token_limit())
            .checked_sub(fixed_input)?
    } else {
        if output_tokens > llm.recommended_max_output() as usize {
            return None;
        }
        llm.synthesis_token_limit().checked_sub(fixed_input)?
    };
    Some(AnnotateBudget {
        max_output_tokens: u32::try_from(output_tokens).ok()?,
        source_bytes: source_tokens.saturating_mul(3),
    })
}

/// Choose the sources that fit `byte_budget`: those sharing the most words
/// with the page (Chinese, Japanese and Korean compared by character pairs),
/// kept in their original order and numbered from 1. Empty when not even
/// one fits.
fn pick_annotate_sources(
    numbered: Vec<NumberedSource>,
    body: &str,
    byte_budget: usize,
) -> Vec<NumberedSource> {
    let cost = |s: &NumberedSource| s.text.len() + ANNOTATE_SOURCE_OVERHEAD_BYTES;
    if numbered.iter().map(cost).sum::<usize>() <= byte_budget {
        return numbered;
    }
    let target = crate::post_ingest::overlap_terms(body);
    let mut ranked: Vec<(usize, f64)> = numbered
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let terms = crate::post_ingest::overlap_terms(&s.text);
            let shared = terms.intersection(&target).count() as f64;
            let norm = ((terms.len().max(1) * target.len().max(1)) as f64).sqrt();
            (i, shared / norm)
        })
        .collect();
    // Higher score first; among equals the newer (later linked) source wins.
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then(b.0.cmp(&a.0)));
    let mut budget = byte_budget;
    let mut keep = vec![false; numbered.len()];
    for (i, _) in ranked {
        let need = cost(&numbered[i]);
        if need <= budget {
            budget -= need;
            keep[i] = true;
        }
    }
    numbered
        .into_iter()
        .zip(keep)
        .filter(|(_, kept)| *kept)
        .enumerate()
        .map(|(i, (mut source, _))| {
            source.index = (i + 1) as u32;
            source
        })
        .collect()
}

pub async fn run_citation_backfill_tick(
    db: &MemoryDB,
    llm: &Arc<dyn LlmProvider>,
    prompts: &PromptRegistry,
) -> Result<(), WenlanError> {
    run_citation_backfill_with_page_limit(db, llm, prompts, BACKFILL_BATCH_SIZE, None)
        .await
        .map(|_| ())
}

/// Advance citation backfill by one selected page. A page without source
/// evidence may finish without an LLM call; a page with evidence performs at
/// most one annotate request.
pub async fn run_citation_backfill_slice(
    db: &MemoryDB,
    llm: &Arc<dyn LlmProvider>,
    prompts: &PromptRegistry,
) -> Result<usize, WenlanError> {
    run_citation_backfill_with_page_limit(db, llm, prompts, 1, None).await
}

/// [`run_citation_backfill_slice`], also writing an annotated page's file in
/// `knowledge_path`. The daemon passes its pages folder: without it the
/// database moves a version ahead of the file, and the page then refuses
/// renames and later edits as holding unsynced changes until a restart's
/// reconcile catches the file up.
pub async fn run_citation_backfill_slice_projected(
    db: &MemoryDB,
    llm: &Arc<dyn LlmProvider>,
    prompts: &PromptRegistry,
    knowledge_path: Option<&std::path::Path>,
) -> Result<usize, WenlanError> {
    run_citation_backfill_with_page_limit(db, llm, prompts, 1, knowledge_path).await
}

async fn run_citation_backfill_with_page_limit(
    db: &MemoryDB,
    llm: &Arc<dyn LlmProvider>,
    prompts: &PromptRegistry,
    page_limit: usize,
    knowledge_path: Option<&std::path::Path>,
) -> Result<usize, WenlanError> {
    match db.rearm_citation_timeouts_once().await {
        Ok(0) => {}
        Ok(rearmed) => log::info!(
            "[citation_backfill] re-armed {rearmed} page(s) that gave up on model timeouts"
        ),
        Err(e) => log::warn!("[citation_backfill] timeout re-arm skipped: {e}"),
    }
    let page_ids = db.get_pages_missing_citations(page_limit).await?;
    let selected = page_ids.len();
    for page_id in page_ids {
        // Read the fence counter FIRST, then the fields it protects. A
        // concurrent source attach resets `citations` to NULL and bumps
        // `source_revision` to re-arm this page for backfill, but never
        // bumps `version` -- threading `source_revision` into every CAS
        // write below closes the window where a stale result computed from
        // evidence read before that attach would otherwise still match on
        // `version` alone and overwrite the freshly-armed page. Reading it
        // in this order (fence, then the fields it protects) also matters:
        // an attach that lands AFTER this read bumps the counter past what
        // we captured, so the CAS below catches it; an attach that lands
        // BEFORE this read is already reflected in the `get_page` that
        // follows, so its source list is never stale. Reading `get_page`
        // first would leave a window where an attach landing between the
        // two reads shows up in `source_revision` but not in
        // `page.source_memory_ids` -- both fences would then pass on a
        // write that still carries the old source list and drops the
        // freshly attached source. Use the tolerant read here: a page
        // deleted between selection (`get_pages_missing_citations`, above)
        // and this read must skip like the `get_page` miss right below it,
        // not abort the whole slice with `get_page_source_revision`'s
        // does-not-exist error. The fence also carries the row's
        // incarnation: a page deleted and re-created under this id between
        // here and the write restarts both counters, and only the token
        // tells the new row from the old.
        let Some(fence) = db.try_get_page_fence(&page_id).await? else {
            continue;
        };
        let source_revision = fence.source_revision;
        let Some(page) = db.get_page(&page_id).await? else {
            continue;
        };

        // Source-only invalidation retains the old occurrence map. The queue
        // restores references without renumbering them against today's sources.
        if db
            .restore_citation_provenance(&page_id, page.version, &fence)
            .await?
            .is_some()
        {
            continue;
        }

        let evidence = db.get_page_evidence(&page_id).await.unwrap_or_default();
        let evidence_sources: Vec<(String, String)> = evidence
            .iter()
            .filter_map(|e| {
                e.locator
                    .clone()
                    .map(|locator| (locator, e.source_kind.clone()))
            })
            .collect();
        let locators: Vec<String> = evidence_sources
            .iter()
            .map(|(locator, _)| locator.clone())
            .collect();
        if locators.is_empty() {
            let changelog = build_backfill_changelog(
                db,
                &page_id,
                page.version,
                "citation backfill gave up: no source evidence",
            )
            .await;
            let landed = db
                .set_page_citations_with_changelog_at_version(
                    &page_id,
                    Some("[]"),
                    &changelog,
                    page.version,
                    source_revision,
                    &fence.incarnation,
                )
                .await?;
            if landed {
                // Terminal write (poison-pilled to `[]`): clean up any
                // attempt row a prior guard-rejection/provider-error left
                // behind for this generation before evidence dropped to
                // zero, so app_metadata doesn't keep a dead row this
                // give-up itself never wrote. Only when our own write
                // landed -- a rejected CAS means the generation moved on
                // and the row here already belongs to something else.
                let _ = db
                    .delete_app_metadata_if_value_starts_with(
                        &attempt_key(&page_id),
                        &attempt_generation(&fence.incarnation, page.version, source_revision),
                    )
                    .await;
            }
            continue;
        }

        let mems = db.get_memories_by_source_ids(&locators).await?;
        let source_kinds: std::collections::HashMap<&str, &str> = evidence_sources
            .iter()
            .map(|(locator, source_kind)| (locator.as_str(), source_kind.as_str()))
            .collect();
        let numbered: Vec<NumberedSource> = mems
            .iter()
            .enumerate()
            .map(|(i, m)| NumberedSource {
                index: (i + 1) as u32,
                source_kind: source_kinds
                    .get(m.source_id.as_str())
                    .copied()
                    .unwrap_or("memory")
                    .to_string(),
                locator: m.source_id.clone(),
                text: m.content.chars().take(SOURCE_TEXT_CAP).collect(),
            })
            .collect();

        if numbered.is_empty() {
            // Non-empty evidence locators that all failed to resolve to
            // content is a provenance data bug (e.g. a genuinely pruned
            // chunk), not an annotate failure -- it must never spend an LLM
            // call or count toward the 3-attempt poison-pill. But leaving
            // `citations` NULL is its own bug: `get_pages_missing_citations`
            // orders NULL pages by `last_modified` (newest first), and this
            // give-up touches neither citations nor last_modified, so the
            // exact same page is re-selected on every later tick -- the
            // same starvation class PR #584 fixed, now starving every page
            // behind this one forever instead of a bounded 3 attempts.
            // Treat it exactly like the "no source evidence" give-up right
            // above: leave the missing-citations selection via `citations =
            // '[]'`, no attempt recorded. Recovery is unchanged -- any
            // source-set change (`link_page_source` / `replace_page_sources`)
            // resets `citations` back to NULL.
            log::warn!(
                "[citation_backfill] page {page_id} has {} source evidence locator(s) that \
                 resolved to zero content rows; giving up without spending an attempt",
                locators.len()
            );
            let changelog = build_backfill_changelog(
                db,
                &page_id,
                page.version,
                &format!(
                    "citation backfill gave up: {} evidence locator(s) resolve to no content",
                    locators.len()
                ),
            )
            .await;
            let landed = db
                .set_page_citations_with_changelog_at_version(
                    &page_id,
                    Some("[]"),
                    &changelog,
                    page.version,
                    source_revision,
                    &fence.incarnation,
                )
                .await?;
            if landed {
                // Terminal write; same landed-gated cleanup as the "no
                // source evidence" give-up above.
                let _ = db
                    .delete_app_metadata_if_value_starts_with(
                        &attempt_key(&page_id),
                        &attempt_generation(&fence.incarnation, page.version, source_revision),
                    )
                    .await;
            }
            continue;
        }

        let budget = annotate_budget(llm.as_ref(), &prompts.annotate_citations, &page.content);
        let numbered = match budget {
            Some(budget) => pick_annotate_sources(numbered, &page.content, budget.source_bytes),
            None => Vec::new(),
        };
        let Some(budget) = budget.filter(|_| !numbered.is_empty()) else {
            // The page is too long for this model to write back with
            // markers, or not one source fits beside it. Asking anyway only
            // spends a model turn on a cut prompt or a cut answer, so give
            // up like the other no-model-call give-ups above, without an
            // attempt. Any page edit or source change re-arms it.
            log::info!(
                "[citation_backfill] page {page_id} ({} bytes) does not fit {}'s window \
                 with a source; giving up without a model call",
                page.content.len(),
                llm.name()
            );
            let changelog = build_backfill_changelog(
                db,
                &page_id,
                page.version,
                "citation backfill gave up: page too long for the model",
            )
            .await;
            let landed = db
                .set_page_citations_with_changelog_at_version(
                    &page_id,
                    Some("[]"),
                    &changelog,
                    page.version,
                    source_revision,
                    &fence.incarnation,
                )
                .await?;
            if landed {
                let _ = db
                    .delete_app_metadata_if_value_starts_with(
                        &attempt_key(&page_id),
                        &attempt_generation(&fence.incarnation, page.version, source_revision),
                    )
                    .await;
            }
            continue;
        };

        let user_prompt = format!(
            "## Page Body\n{}\n\n## Numbered Sources\n{}",
            page.content,
            build_numbered_block(&numbered)
        );
        let raw = match llm
            .generate(LlmRequest {
                system_prompt: Some(prompts.annotate_citations.clone()),
                user_prompt,
                max_tokens: budget.max_output_tokens,
                temperature: 0.0,
                label: Some("citation_annotate".to_string()),
                timeout_secs: Some(crate::llm_provider::PAGE_OUTPUT_TIMEOUT_SECS),
            })
            .await
        {
            Ok(raw) => raw,
            Err(error) => {
                log::warn!("[citation_backfill] page {page_id} provider error: {error}");
                record_annotate_failure(
                    db,
                    &page_id,
                    &fence.incarnation,
                    page.version,
                    source_revision,
                    "citation backfill gave up: provider error after 3 attempts",
                )
                .await?;
                continue;
            }
        };
        let out = crate::llm_provider::strip_think_tags(&raw)
            .trim()
            .to_string();

        // ⚖ deterministic prose guard: markers-stripped output must equal the
        // input body (whitespace-normalized) — legacy prose is never changed
        // by this sweep.
        let same =
            normalize_ws(&strip_markers(&out)) == normalize_ws(&strip_markers(&page.content));
        // The guard compares text with whitespace collapsed, so the model's
        // copy may have lost line and paragraph breaks ("signal.\n\nDefault"
        // came back as "signal. [6] Default"). Keep the page's own text and
        // carry only the markers over.
        let out = if same {
            transplant_markers(&page.content, &out)
        } else {
            None
        };
        if let Some(out) = out {
            let (body, cites, stats) = process_citation_output(&out, &numbered);
            if cites.is_empty() {
                // Zero markers is a failed attempt per spec §6 ("guard
                // rejections OR zero markers") — retry up to
                // MAX_ANNOTATE_ATTEMPTS instead of draining the page on the
                // first pass.
                record_annotate_failure(
                    db,
                    &page_id,
                    &fence.incarnation,
                    page.version,
                    source_revision,
                    "citation backfill gave up: zero markers after 3 attempts",
                )
                .await?;
            } else {
                let json = serde_json::to_string(&cites).unwrap_or_else(|_| "[]".into());
                let changelog =
                    build_backfill_changelog(db, &page_id, page.version + 1, &stats.summary())
                        .await;
                let existing_sources: Vec<&str> =
                    page.source_memory_ids.iter().map(String::as_str).collect();
                // Fenced on BOTH version and source_revision: a concurrent
                // source attach (`link_page_source`) re-arms this page
                // (citations -> NULL, source_revision bumped) without
                // touching `version`, so a version-only CAS here would still
                // match and overwrite the freshly-armed page with a stale
                // annotate result computed from evidence read before that
                // attach. `source_revision` was captured before `page` (see
                // the read-order note above), before the evidence read.
                let committed = db
                    .try_update_page_content_with_changelog_at_versions(
                        &page_id,
                        &body,
                        &existing_sources,
                        &changelog,
                        Some(&json),
                        page.version,
                        source_revision,
                        &fence.incarnation,
                        None,
                    )
                    .await?;
                if committed {
                    if let Some(path) = knowledge_path {
                        project_annotated_page(db, path, &page_id).await;
                    }
                    // Terminal write (citations now populated): delete
                    // rather than reset the counter so app_metadata doesn't
                    // keep a dead row per generation forever. Only because
                    // our own write landed -- see the give-up branches
                    // above for why an unlanded CAS must leave the row.
                    let _ = db
                        .delete_app_metadata_if_value_starts_with(
                            &attempt_key(&page_id),
                            &attempt_generation(&fence.incarnation, page.version, source_revision),
                        )
                        .await;
                }
            }
        } else {
            record_annotate_failure(
                db,
                &page_id,
                &fence.incarnation,
                page.version,
                source_revision,
                "citation backfill gave up: annotate guard rejected 3x",
            )
            .await?;
        }
    }
    Ok(selected)
}

/// Write the page's file after an annotate commit, the way page growth does.
/// A refused or failed write is logged; the next restart's reconcile repairs
/// a file left behind.
async fn project_annotated_page(db: &MemoryDB, knowledge_path: &std::path::Path, page_id: &str) {
    let page = match db.get_page(page_id).await {
        Ok(Some(page)) => page,
        Ok(None) => return,
        Err(error) => {
            log::warn!("[citation_backfill] page {page_id} re-read for its file failed: {error}");
            return;
        }
    };
    let projection =
        crate::export::knowledge::KnowledgeProjectionWrite::new(knowledge_path.to_path_buf(), db);
    match projection.write_page_gated(db, &page).await {
        Ok(Some(path)) => log::info!("[citation_backfill] wrote page to {path}"),
        Ok(None) => log::debug!("[citation_backfill] not projecting page {page_id}"),
        Err(error) => log::warn!("[citation_backfill] page {page_id} file write failed: {error}"),
    }
}

/// What the daemon made of the `[n]` markers in a page an AI tool wrote.
pub enum WriteCitations {
    /// The page cites nothing, so there is nothing to check.
    Uncited {
        snapshots: Vec<crate::db::CitationSourceSnapshot>,
    },
    /// Each cited sentence was checked against its source. `body` is the
    /// page with markers that point nowhere removed; `summary` is the count
    /// line recorded on the page's history.
    Checked {
        body: String,
        citations_json: String,
        summary: String,
        snapshots: Vec<crate::db::CitationSourceSnapshot>,
    },
}

/// The refusal for a write naming sources the target scope cannot read, or
/// `None` when there are none. It names each unreadable source only by
/// its 1-based position in the caller's own `source_ids` and says whether the
/// target is unfiled, so the caller can tell which ids to fix without learning
/// anything about a memory outside its scope: a memory in another Space reads
/// exactly like one that is gone.
fn refusal_for_positions(
    positions: &[usize],
    scope: &crate::read_scope::ReadScope,
) -> Option<String> {
    if positions.is_empty() {
        return None;
    }
    let target = match scope {
        crate::read_scope::ReadScope::Uncategorized => "unfiled",
        crate::read_scope::ReadScope::Space(_) => "space",
        crate::read_scope::ReadScope::Global => "global",
    };
    let positions: Vec<String> = positions.iter().map(ToString::to_string).collect();
    Some(format!(
        "source_read_refused: positions={} target={target}; source unavailable, ambiguous, \
         or incomplete in the target Space; reread exact sources and check scope",
        positions.join(",")
    ))
}

/// The page as it stands, for a write that read it first (UX-WHO-2). Such a
/// write may keep sources the page's Space can no longer
/// read, as long as it leaves every sentence citing them exactly as it was:
/// those sentences keep their recorded citations, and only what the write
/// changed is checked against its sources.
pub struct PageAsItStands<'a> {
    pub body: &'a str,
    pub citations: &'a [PageCitation],
    pub source_ids: &'a [String],
    /// Sources an earlier version of this page linked, which may be linked
    /// again though the page's Space cannot read them.
    pub earlier: &'a [String],
    /// Set for a writer that reaches the person's whole library: a changed
    /// sentence may then cite a source the page already has in another Space.
    pub other_spaces: Option<OtherSpaces<'a>>,
}

/// The page a writer reaching the whole library changes. Whether it may take
/// text from another Space is
/// [`crate::db::derived_space::SpaceFacts::may_mix`]'s to say.
#[derive(Clone, Copy)]
pub struct OtherSpaces<'a> {
    pub page: &'a str,
    pub space: Option<&'a str>,
}

/// The page's own source order, when a write sends its source list back as
/// read and its text still uses the page's numbers: at least one statement
/// came back word for word with a number the two orders read differently. A
/// writer that renumbered the text to match the list is taken at its word.
fn order_the_text_kept(
    content: &str,
    sent: &[String],
    current: &PageAsItStands<'_>,
) -> Option<Vec<String>> {
    if current.source_ids != sent {
        return None;
    }
    let own = source_ids_in_marker_order(sent, current.citations);
    let old_body = normalize_markers(current.body);
    let old: std::collections::HashSet<(&str, u32)> = cited_statements(&old_body).collect();
    let content = normalize_markers(content);
    let kept_numbers = cited_statements(&content).any(|(text, marker)| {
        let index = (marker as usize).wrapping_sub(1);
        sent.get(index) != own.get(index) && old.contains(&(text, marker))
    });
    kept_numbers.then_some(own)
}

/// Each marker with the words before it, back to the marker or line before.
fn cited_statements(text: &str) -> impl Iterator<Item = (&str, u32)> {
    words_before_markers(text)
        .zip(marker_numbers(text))
        .filter(|(words, _)| !words.is_empty())
}

fn words_before_markers(text: &str) -> impl Iterator<Item = &str> {
    let mut start = 0;
    marker_spans(text).into_iter().map(move |(at, end)| {
        let before = &text[start..at];
        start = end;
        let words = before.rsplit('\n').next().unwrap_or(before);
        words.trim_matches(|c: char| !c.is_alphanumeric())
    })
}

/// Whether a write corrects a page that already has too few matching
/// citations: it may leave no more of them unmatched than there were, nor take
/// off the last one that matches. Without this, not even a wrong sentence could
/// be taken off such a page. A page above the bar has to stay above it.
fn corrects_a_weak_page(
    content: &str,
    numbered: &[NumberedSource],
    chunks: &MemoryChunks,
    current: &PageAsItStands<'_>,
) -> bool {
    let old_body = normalize_markers(current.body);
    if !citations_line_up(&old_body, current.citations) {
        return false;
    }
    // Each old number means the source its own record names. With one of them
    // unread or left out, how the page stood can't be told.
    let last = current.citations.iter().map(|c| c.marker).max();
    let mut old = Vec::new();
    for index in 1..=last.unwrap_or(0) {
        let named = current.citations.iter().find(|c| c.marker == index);
        let known = match named {
            Some(cite) => numbered
                .iter()
                .find(|s| s.locator == cite.locator && !s.text.is_empty()),
            // No sentence uses this number.
            None => numbered.first(),
        };
        let Some(source) = known else {
            return false;
        };
        old.push(NumberedSource {
            index,
            ..source.clone()
        });
    }
    let (_, _, had) = process_with_chunks(&old_body, &old, chunks);
    let (_, _, has) = process_with_chunks(content, numbered, chunks);
    had.insufficient_support()
        && has.stripped == 0
        && has.unverified <= had.unverified
        && (has.verified > 0 || had.verified == 0)
}

/// Which cited paragraphs of a write are carried over unchanged from the
/// page as it stands.
struct CarriedCitations {
    /// New occurrence number -> the record the page already had for it.
    kept: std::collections::HashMap<u32, PageCitation>,
    /// Marker numbers cited anywhere in `changed`.
    changed_markers: std::collections::BTreeSet<u32>,
}

/// A cited paragraph is carried when it is byte-identical to exactly one
/// paragraph of the current page (and appears once in the write), and each
/// of its markers names the same source the current record names. Anything
/// else is treated as changed and checked like any other write.
fn carry_unchanged_citations(
    clean: &str,
    current: &PageAsItStands<'_>,
    source_ids: &[String],
) -> CarriedCitations {
    use std::collections::{BTreeSet, HashMap};
    let old_body = normalize_markers(current.body);
    let old_spans = marker_spans(&old_body);
    let map_ok = old_spans.len() == current.citations.len();
    let mut old_paragraphs: HashMap<&str, Vec<(usize, Vec<(usize, usize)>)>> = HashMap::new();
    let mut offset = 0usize;
    for paragraph in RE_PARAGRAPH_BREAK.split(&old_body) {
        let start = paragraph.as_ptr() as usize - old_body.as_ptr() as usize;
        let spans: Vec<_> = old_spans
            .iter()
            .filter(|&&(at, _)| (start..start + paragraph.len()).contains(&at))
            .map(|&(a, b)| (a - start, b - start))
            .collect();
        offset += spans.len();
        old_paragraphs
            .entry(paragraph)
            .or_default()
            .push((offset - spans.len(), spans));
    }
    let mut new_counts: HashMap<&str, usize> = HashMap::new();
    for paragraph in RE_PARAGRAPH_BREAK.split(clean) {
        *new_counts.entry(paragraph).or_default() += 1;
    }
    let mut kept = HashMap::new();
    let mut changed_markers = BTreeSet::new();
    let mut occurrence = 0u32;
    let new_spans = marker_spans(clean);
    for paragraph in RE_PARAGRAPH_BREAK.split(clean) {
        let start = paragraph.as_ptr() as usize - clean.as_ptr() as usize;
        let relative: Vec<_> = new_spans
            .iter()
            .filter(|&&(at, _)| (start..start + paragraph.len()).contains(&at))
            .map(|&(a, b)| (a - start, b - start))
            .collect();
        let markers: Vec<u32> = new_spans
            .iter()
            .filter(|&&(at, _)| (start..start + paragraph.len()).contains(&at))
            .map(|&(at, end)| clean[at + 1..end - 1].parse().unwrap_or(0))
            .collect();
        if markers.is_empty() {
            continue;
        }
        let start = old_paragraphs
            .get(paragraph)
            .filter(|starts| {
                map_ok && starts.len() == 1 && new_counts[paragraph] == 1 && starts[0].1 == relative
            })
            .map(|starts| starts[0].0);
        let records: Option<Vec<PageCitation>> = start.and_then(|start| {
            markers
                .iter()
                .enumerate()
                .map(|(local, &marker)| {
                    let wanted = u32::try_from(start + local + 1).ok()?;
                    let old = current.citations.iter().find(|c| c.occurrence == wanted)?;
                    let locator = source_ids.get((marker as usize).checked_sub(1)?)?;
                    (old.marker == marker && &old.locator == locator).then(|| old.clone())
                })
                .collect()
        });
        match records {
            Some(records) => {
                for mut record in records {
                    occurrence += 1;
                    record.occurrence = occurrence;
                    kept.insert(occurrence, record);
                }
            }
            None => {
                occurrence += u32::try_from(markers.len()).unwrap_or(u32::MAX);
                changed_markers.extend(markers);
            }
        }
    }
    CarriedCitations {
        kept,
        changed_markers,
    }
}

/// Check the `[n]` markers in a page an AI tool is writing, where `[n]` is
/// the n-th id in `source_ids`. A page with no sources, or no markers, is
/// left as written. The same check the automatic run and steep on demand
/// apply, at the moment of writing. `Ok(Err(counts))` when too few cited
/// sentences match their source: the caller writes nothing and hands the
/// counts back so the tool can fix its citations. `scope` is the caller's
/// Space lock: a memory outside it is read as one that is gone, so the check
/// never tells a locked caller what another Space's memory says.
pub async fn check_write_citations(
    db: &MemoryDB,
    content: &str,
    source_ids: &[String],
    scope: &crate::read_scope::ReadScope,
) -> Result<Result<WriteCitations, String>, WenlanError> {
    check_write_citations_keeping(db, content, source_ids, scope, None, false).await
}

/// [`check_write_citations`] for a rewrite of a page the writer read first.
/// When some named sources cannot be read where the page lives, the write is
/// still accepted if each of those sources is or was on the page and no
/// sentence the write changed cites one: the unchanged cited paragraphs keep
/// their recorded citations, and only the changed ones are checked. A changed
/// sentence citing an unreadable source is refused, unless the page already
/// has that source, the writer reaches the whole library and nobody else
/// reads the page ([`OtherSpaces`]): then it is checked against its source.
///
/// `restoring`: the page puts back text it had before, so too few matches
/// refuse nothing; the ones that don't match are marked as weak. Nor does a
/// source a newer memory has replaced since, which no longer backs anything.
pub async fn check_write_citations_keeping(
    db: &MemoryDB,
    content: &str,
    source_ids: &[String],
    scope: &crate::read_scope::ReadScope,
    current: Option<PageAsItStands<'_>>,
    restoring: bool,
) -> Result<Result<WriteCitations, String>, WenlanError> {
    // Without sources a bracketed number is just text the writer typed.
    if source_ids.is_empty() {
        return Ok(Ok(WriteCitations::Uncited {
            snapshots: Vec::new(),
        }));
    }
    // A page can list its sources in another order than its text numbers
    // them. A write that keeps those numbers still means what the text meant.
    let sent = source_ids;
    let own_order = current
        .as_ref()
        .and_then(|current| order_the_text_kept(content, sent, current));
    let source_ids = own_order.as_deref().unwrap_or(sent);
    let mut resolved = db.citation_sources(source_ids, scope).await?;
    let mut carried = None;
    // Sources read from another Space than the page's.
    let mut elsewhere = std::collections::BTreeSet::new();
    let replaced = if restoring {
        db.replaced_sources(source_ids, scope).await?
    } else {
        Default::default()
    };
    let unread: Vec<usize> = resolved
        .iter()
        .enumerate()
        .filter(|(index, source)| source.is_none() && !replaced.contains(&source_ids[*index]))
        .map(|(index, _)| index + 1)
        .collect();
    if let Some(refusal) = refusal_for_positions(&unread, scope) {
        let Some(current) = &current else {
            return Err(WenlanError::Validation(refusal));
        };
        let clean = clean_markers(content, source_ids.len(), &mut 0);
        let carry = carry_unchanged_citations(&clean, current, source_ids);
        let mut blocked = Vec::new();
        for position in unread {
            let id = &source_ids[position - 1];
            let linked = current.source_ids.contains(id);
            let changed =
                u32::try_from(position).is_ok_and(|marker| carry.changed_markers.contains(&marker));
            if !changed && (linked || current.earlier.contains(id)) {
                continue;
            }
            let found = match current.other_spaces.filter(|_| linked) {
                Some(page) => source_in_another_space(db, id, page).await?,
                None => None,
            };
            match found {
                Some(source) => {
                    resolved[position - 1] = Some(source);
                    elsewhere.insert(id.clone());
                }
                None => blocked.push(position),
            }
        }
        let mut blocking: Vec<usize> = blocked
            .into_iter()
            // The writer knows the sources by their place in its own list.
            .filter_map(|position| sent.iter().position(|id| *id == source_ids[position - 1]))
            .map(|index| index + 1)
            .collect();
        blocking.sort_unstable();
        if let Some(refusal) = refusal_for_positions(&blocking, scope) {
            return Err(WenlanError::Validation(refusal));
        }
        carried = Some(carry);
    }
    if marker_spans(&normalize_markers(content)).is_empty() {
        return Ok(Ok(WriteCitations::Uncited {
            snapshots: resolved
                .into_iter()
                .flatten()
                .map(|source| source.snapshot)
                .collect(),
        }));
    }
    let chunks = take_memory_chunks(&mut resolved);
    let numbered: Vec<NumberedSource> = source_ids
        .iter()
        .zip(&resolved)
        .enumerate()
        .map(|(i, (id, source))| NumberedSource {
            index: u32::try_from(i + 1).unwrap_or(u32::MAX),
            locator: id.clone(),
            // Scoring mode is internal. Restore the stored evidence kind below;
            // a file indexed in Wenlan remains a memory edge under its opaque ID.
            source_kind: source
                .as_ref()
                .map(|s| match s.snapshot.source.as_str() {
                    "file" => "external_file".into(),
                    "webpage" => "external_url".into(),
                    _ => s.source_kind.clone(),
                })
                .unwrap_or_else(|| "memory".into()),
            text: source.as_ref().map(|s| s.text.clone()).unwrap_or_default(),
        })
        .collect();
    // A source in another Space is judged by the normal rule.
    let accept_weak = restoring
        || current
            .as_ref()
            .filter(|_| elsewhere.is_empty())
            .is_some_and(|page| corrects_a_weak_page(content, &numbered, &chunks, page));
    let mut checked = match &carried {
        None => check_numbered_citations(content, &numbered, &chunks, accept_weak)?,
        Some(carry) => check_carried_citations(content, &numbered, carry, &chunks, accept_weak)?,
    };
    if let Ok(WriteCitations::Checked {
        citations_json,
        snapshots,
        summary,
        body,
    }) = &mut checked
    {
        let mut citations: Vec<PageCitation> = serde_json::from_str(citations_json)?;
        for citation in &mut citations {
            // A carried record keeps the version it was checked against.
            if carried
                .as_ref()
                .is_some_and(|carry| carry.kept.contains_key(&citation.occurrence))
            {
                continue;
            }
            if let Some(source) = resolved
                .get(citation.marker.saturating_sub(1) as usize)
                .and_then(Option::as_ref)
            {
                citation.source_kind = source.source_kind.clone();
                citation.cited_version = Some(source.snapshot.version);
                citation.cited_digest = Some(source.snapshot.text_digest.clone());
            }
        }
        *citations_json = serde_json::to_string(&citations)?;
        *snapshots = resolved
            .into_iter()
            .flatten()
            .map(|source| source.snapshot)
            .collect();
        let original = citations_json.clone();
        // The page can't read `elsewhere` either: it shows those sentences as
        // not checked, though the write was let through on them.
        *citations_json = db
            .downgrade_inactive_citations(body, citations_json, snapshots, elsewhere)
            .await?;
        if *citations_json != original {
            let current: Vec<PageCitation> = serde_json::from_str(citations_json)?;
            // Every citation whose words match is put back to "not checked"
            // here, which says nothing about its source.
            if current.iter().any(|citation| citation.historical) {
                *summary = summarize_citations(&current, SOURCE_CHANGED_NOTE);
            } else if carried.is_none() {
                *summary = summarize_citations(&current, "");
            }
        }
    }
    Ok(checked)
}

/// A source the page cites from another Space, when nobody else reads the page.
async fn source_in_another_space(
    db: &MemoryDB,
    id: &String,
    page: OtherSpaces<'_>,
) -> Result<Option<crate::db::CitationSource>, WenlanError> {
    let scope = crate::read_scope::ReadScope::Global;
    let Some(source) = db
        .citation_sources(std::slice::from_ref(id), &scope)
        .await?
        .pop()
        .flatten()
    else {
        return Ok(None);
    };
    // Reads the sharing settings: not on the async thread.
    let facts = tokio::task::spawn_blocking(crate::db::derived_space::SpaceFacts::here)
        .await
        .unwrap_or_default();
    let from = source.snapshot.space.as_deref();
    Ok(facts
        .may_mix(Some(page.page), page.space, from)
        .then_some(source))
}

/// Said when a page can't be rewritten from its sources (see
/// [`SourcesOutside::allowed`]).
pub(crate) const OTHERS_READ_THE_PAGE: &str =
    "This page draws on memories saved in another Space, and other people read this page or \
     may come to. Update it yourself, so nothing from those memories is shared by mistake.";

/// The sources a rewrite reads that are saved outside the page's own Space.
pub(crate) struct SourcesOutside {
    ids: std::collections::BTreeSet<String>,
    /// Whether the AI may write from them into the page: only when nobody else
    /// reads it ([`crate::db::derived_space::SpaceFacts::may_mix`]).
    pub(crate) allowed: bool,
    /// The Space that answer was given for, which the write must still find
    /// the page in. `None` when every source is in the page's own Space.
    pub(crate) space_guard: Option<crate::read_scope::ReadScope>,
}

impl SourcesOutside {
    pub(crate) async fn read(
        db: &MemoryDB,
        page: &crate::pages::Page,
        ids: &[String],
    ) -> Result<Self, WenlanError> {
        let space = crate::space_context::normalize_unfiled_space(page.space.clone());
        let own = match &space {
            Some(space) => crate::read_scope::ReadScope::Space(space.clone()),
            None => crate::read_scope::ReadScope::Uncategorized,
        };
        let outside = db.other_spaces_of_sources(ids, &own).await?;
        if outside.is_empty() {
            return Ok(Self {
                ids: Default::default(),
                allowed: true,
                space_guard: None,
            });
        }
        // Reads the sharing settings: not on the async thread.
        let facts = tokio::task::spawn_blocking(crate::db::derived_space::SpaceFacts::here)
            .await
            .unwrap_or_default();
        let allowed = outside
            .iter()
            .all(|(_, from)| facts.may_mix(Some(&page.id), space.as_deref(), from.as_deref()));
        Ok(Self {
            ids: outside.into_iter().map(|(id, _)| id).collect(),
            allowed,
            space_guard: Some(own),
        })
    }

    /// The citations of a rewrite as the page will show them, and their count.
    /// One to a source outside its Space reads as not checked, which lets the
    /// write through; without this the whole rewrite is refused. Only for an
    /// `allowed` rewrite. A source that was replaced or can't be read is not
    /// marked, so it is still refused.
    pub(crate) async fn mark(
        &self,
        db: &MemoryDB,
        body: &str,
        citations_json: String,
        summary: String,
    ) -> Result<(String, String), WenlanError> {
        let citations: Vec<PageCitation> = serde_json::from_str(&citations_json)?;
        let mut marked = std::collections::BTreeSet::new();
        for id in &self.ids {
            if !citations.iter().any(|cite| cite.locator == *id) {
                continue;
            }
            let read = db
                .citation_sources(
                    std::slice::from_ref(id),
                    &crate::read_scope::ReadScope::Global,
                )
                .await;
            match read {
                Ok(found) if found.iter().any(Option::is_some) => {
                    marked.insert(id.clone());
                }
                Ok(_) | Err(WenlanError::Validation(_)) => {}
                Err(error) => return Err(error),
            }
        }
        if marked.is_empty() {
            return Ok((citations_json, summary));
        }
        let json = db
            .downgrade_inactive_citations(body, &citations_json, &[], marked)
            .await?;
        let summary = summarize_citations(
            &serde_json::from_str::<Vec<PageCitation>>(&json)?,
            SOURCE_CHANGED_NOTE,
        );
        Ok((json, summary))
    }
}

/// Said when the page's readers can't count on every source it cites.
pub(crate) const SOURCE_CHANGED_NOTE: &str =
    "A source this page cites was archived or changed, or is in another Space. \
     Open the page and review those lines.";

/// The citation line a person reads on a page's history: how many citations
/// share words with their source, are not confirmed by it, or wait to be checked, then one note.
pub(crate) fn plain_citation_summary(
    verified: usize,
    unverified: usize,
    unchecked: usize,
    note: &str,
) -> String {
    format!(
        "{verified} share words with their source, {unverified} not confirmed by it, {unchecked} not checked yet. {note}"
    )
    .trim_end()
    .to_string()
}

/// [`plain_citation_summary`] of a page's records.
pub(crate) fn summarize_citations(records: &[PageCitation], note: &str) -> String {
    let unverified = records.iter().filter(|c| c.status == "unverified").count();
    let shared = records
        .iter()
        .filter(|c| c.status != "unverified" && c.shares_words())
        .count();
    plain_citation_summary(
        shared,
        unverified,
        records.len() - shared - unverified,
        note,
    )
}

/// Said on a version whose one changed stretch kept its source numbers.
pub const CARRIED_NOTE: &str = "The changed lines keep their sources and are not checked yet.";

/// The records for an earlier version's text that is put back: every number
/// keeps the source it had then and waits to be checked again. `recorded` is
/// what was kept for that version, empty when its text had no citations. A
/// version nothing was kept for reads `[n]` as the n-th of `linked`.
/// A source no longer among `source_ids` is kept as a past reference, so the
/// numbers after it do not move to another source.
pub(crate) fn restored_citations(
    body: &str,
    recorded: Option<Vec<PageCitation>>,
    linked: &[String],
    kinds: &std::collections::HashMap<String, String>,
    source_ids: &[String],
) -> Option<Vec<PageCitation>> {
    let mut records = match recorded {
        Some(records) if citations_line_up(body, &records) => records,
        Some(_) => return None,
        None => marker_numbers(&normalize_markers(body))
            .into_iter()
            .enumerate()
            .map(|(index, marker)| {
                let locator = linked.get((marker as usize).checked_sub(1)?)?;
                Some(PageCitation {
                    occurrence: u32::try_from(index + 1).ok()?,
                    marker,
                    source_kind: kinds
                        .get(locator)
                        .cloned()
                        .unwrap_or_else(|| "memory".into()),
                    locator: locator.clone(),
                    score: 0.0,
                    status: String::new(),
                    scope: "sentence".into(),
                    cited_version: None,
                    cited_digest: None,
                    disproven: false,
                    checked_by: None,
                    words: None,
                    pdf_target: None,
                    historical: false,
                })
            })
            .collect::<Option<Vec<_>>>()?,
    };
    for record in &mut records {
        record.status = "unevaluated".into();
        record.checked_by = None;
        record.words = None;
        record.score = 0.0;
        record.disproven = false;
        if source_ids.contains(&record.locator) {
            record.historical = false;
        } else if linked.contains(&record.locator) {
            record.historical = true;
        }
    }
    (!records.is_empty()).then_some(records)
}

/// The citation line for a version put back by [`restored_citations`].
pub fn restored_citation_summary(records: &[PageCitation]) -> String {
    plain_citation_summary(
        0,
        0,
        records.len(),
        "These lines point to the sources they had in that version.",
    )
}

/// Whether `new` has the same `[n]` numbers as `old`, in the same order.
pub fn same_marker_numbers(old: &str, new: &str) -> bool {
    marker_numbers(&normalize_markers(old)) == marker_numbers(&normalize_markers(new))
}

/// Whether a page's source records line up one to one with its `[n]`
/// numbers: one record for each number, in order, with that number.
pub fn citations_line_up(body: &str, citations: &[PageCitation]) -> bool {
    let markers = marker_numbers(&normalize_markers(body));
    markers.len() == citations.len()
        && markers.iter().enumerate().all(|(index, &marker)| {
            let mut matching = citations
                .iter()
                .filter(|c| usize::try_from(c.occurrence).is_ok_and(|o| o == index + 1));
            matching.next().is_some_and(|c| c.marker == marker) && matching.next().is_none()
        })
}

/// Read old maps written when numbers in code also received records.
pub(crate) fn repair_code_citations(body: &str, citations: &mut Vec<PageCitation>) {
    if citations_line_up(body, citations) {
        return;
    }
    let body = normalize_markers(body);
    let raw = raw_marker_spans(&body);
    let real = marker_spans(&body);
    if raw.len() != citations.len() || raw.len() == real.len() {
        return;
    }
    let mut repaired = Vec::new();
    for (index, &(start, end)) in raw.iter().enumerate() {
        let mut matching = citations
            .iter()
            .filter(|c| c.occurrence as usize == index + 1);
        let Some(record) = matching.next() else {
            return;
        };
        if matching.next().is_some()
            || body[start + 1..end - 1].parse::<u32>().ok() != Some(record.marker)
        {
            return;
        }
        if real.contains(&(start, end)) {
            let mut record = record.clone();
            record.occurrence = (repaired.len() + 1) as u32;
            repaired.push(record);
        }
    }
    *citations = repaired;
}

fn marker_numbers(body: &str) -> Vec<u32> {
    marker_spans(body)
        .into_iter()
        .map(|(start, end)| body[start + 1..end - 1].parse().unwrap_or(0))
        .collect()
}

/// The page's citation records carried onto `new`, a body that differs from
/// `old` in one stretch and has the same source numbers in the same order.
/// Nothing is read again: each record keeps its source and its check, except
/// those of a sentence the stretch touches (and, for a record checked by its
/// paragraph, that paragraph), which are set to not checked and lose their PDF
/// passage. `None` when the
/// numbers moved or the records do not match them one for one.
pub fn carry_citations_over_one_change(
    old: &str,
    citations: &[PageCitation],
    new: &str,
) -> Option<Vec<PageCitation>> {
    let (old, new) = (normalize_markers(old), normalize_markers(new));
    let markers = marker_numbers(&new);
    if markers != marker_numbers(&old) || markers.len() != citations.len() {
        return None;
    }
    let mut records = Vec::with_capacity(markers.len());
    for (index, &marker) in markers.iter().enumerate() {
        let occurrence = u32::try_from(index + 1).ok()?;
        let mut matching = citations.iter().filter(|c| c.occurrence == occurrence);
        let record = matching.next().filter(|c| c.marker == marker)?;
        if matching.next().is_some() {
            return None;
        }
        records.push(record.clone());
    }
    // The changed stretch of `new`, on character boundaries.
    let mut head = old
        .bytes()
        .zip(new.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    while !new.is_char_boundary(head) {
        head -= 1;
    }
    let room = old.len().min(new.len()) - head;
    let mut tail = old
        .bytes()
        .rev()
        .zip(new.bytes().rev())
        .take(room)
        .take_while(|(a, b)| a == b)
        .count();
    while !new.is_char_boundary(new.len() - tail) {
        tail -= 1;
    }
    // A record is not checked any more when its sentence (or, for a
    // paragraph record, its paragraph) touches the change, as the page read
    // before it or as it reads after: an added full stop can move a number
    // out of the sentence that changed.
    let before = changed_records(&old, head, old.len() - tail);
    let after = changed_records(&new, head, new.len() - tail);
    for (index, record) in records.iter_mut().enumerate() {
        let paragraph = record.scope == "paragraph";
        let changed = |marks: &[(bool, bool)]| {
            marks
                .get(index)
                .is_some_and(|&(sentence, para)| sentence || (paragraph && para))
        };
        if changed(&before) || changed(&after) {
            record.status = "unevaluated".into();
            record.checked_by = None;
            record.words = None;
            record.score = 0.0;
            record.disproven = false;
            // The passage was picked for the words that changed.
            record.pdf_target = None;
        }
    }
    Some(records)
}

/// For each marker of `body`, in order: whether the sentence it cites, and
/// whether its paragraph, touches the bytes `from..to`. Sentences and
/// paragraphs are found on the text without its markers, as the check that
/// made the records found them.
fn changed_records(body: &str, from: usize, to: usize) -> Vec<(bool, bool)> {
    let spans = marker_spans(body);
    let to_bare = |raw: usize| {
        raw - spans
            .iter()
            .map(|&(start, stop)| stop.min(raw).saturating_sub(start))
            .sum::<usize>()
    };
    let mut bare = String::new();
    let mut at = Vec::new();
    let mut end = 0;
    for &(start, stop) in &spans {
        bare.push_str(&body[end..start]);
        at.push(bare.len());
        end = stop;
    }
    bare.push_str(&body[end..]);
    let (from, to) = (to_bare(from), to_bare(to));
    let (sentences, owners) = cited_sentences(&bare, &at);
    let touches = |(start, stop): (usize, usize)| start <= to && from <= stop;
    let paragraph = |at: usize| {
        let start = bare[..at].rfind("\n\n").map_or(0, |i| i + 2);
        let stop = bare[at..].find("\n\n").map_or(bare.len(), |i| at + i);
        (start, stop)
    };
    at.iter()
        .zip(&owners)
        .map(|(&at, &owner)| {
            (
                sentences.get(owner).is_some_and(|&span| touches(span)),
                touches(paragraph(at)),
            )
        })
        .collect()
}

/// The citation line for a version written by
/// [`carry_citations_over_one_change`].
pub fn carried_citation_summary(records: &[PageCitation]) -> String {
    summarize_citations(records, CARRIED_NOTE)
}

/// The gate for a person-asked write that keeps unchanged cited paragraphs:
/// only the changed paragraphs are checked and gated; the unchanged ones get
/// back the records the page already had.
fn check_carried_citations(
    content: &str,
    numbered: &[NumberedSource],
    carry: &CarriedCitations,
    chunks: &MemoryChunks,
    accept_weak: bool,
) -> Result<Result<WriteCitations, String>, WenlanError> {
    let (body, mut cites, _) = process_with_chunks(content, numbered, chunks);
    if !accept_weak && !carry.changed_markers.is_empty() {
        let changed = cites
            .iter()
            .filter(|cite| !carry.kept.contains_key(&cite.occurrence));
        let (verified, unverified) = changed.fold((0, 0), |(verified, unverified), cite| {
            if cite.status == "verified" {
                (verified + 1, unverified)
            } else {
                (verified, unverified + 1)
            }
        });
        let stats = CitationStats {
            verified,
            unverified,
            stripped: 0,
        };
        if stats.insufficient_support() {
            return Ok(Err(stats.summary()));
        }
    }
    for citation in &mut cites {
        if let Some(kept) = carry.kept.get(&citation.occurrence) {
            *citation = kept.clone();
        }
    }
    let summary = summarize_citations(
        &cites,
        &format!(
            "{} unchanged citations were kept as they were.",
            carry.kept.len()
        ),
    );
    Ok(Ok(WriteCitations::Checked {
        body,
        citations_json: serde_json::to_string(&cites)?,
        summary,
        snapshots: Vec::new(),
    }))
}

/// The gate itself, on sources already numbered: refused when no cited
/// sentence matches its source or more fail than match, unless `accept_weak`:
/// a restored version, or a write that [`corrects_a_weak_page`].
fn check_numbered_citations(
    content: &str,
    numbered: &[NumberedSource],
    chunks: &MemoryChunks,
    accept_weak: bool,
) -> Result<Result<WriteCitations, String>, WenlanError> {
    let (body, cites, stats) = process_with_chunks(content, numbered, chunks);
    if !accept_weak && stats.insufficient_support() {
        return Ok(Err(stats.summary()));
    }
    Ok(Ok(WriteCitations::Checked {
        body,
        citations_json: serde_json::to_string(&cites)?,
        summary: stats.summary(),
        snapshots: Vec::new(),
    }))
}

#[cfg(test)]
mod tests {
    /// A version kept with no citations had bracketed numbers as plain text;
    /// only a version nothing was kept for is read by its source order.
    #[test]
    fn restored_citations_never_turn_plain_numbers_into_references() {
        let ids = ["a".to_string(), "b".to_string()];
        let kinds = std::collections::HashMap::new();
        let read = |kept| {
            super::restored_citations("Water boils at sea level [2].", kept, &ids, &kinds, &ids)
        };
        assert!(read(Some(Vec::new())).is_none());
        assert_eq!(read(None).unwrap()[0].locator, "b");
    }

    fn sentence_reference(occurrence: u32, marker: u32, locator: &str) -> PageCitation {
        PageCitation {
            occurrence,
            marker,
            source_kind: "external_file".into(),
            locator: locator.into(),
            score: 0.91,
            status: "verified".into(),
            scope: "sentence".into(),
            cited_version: Some(4),
            cited_digest: Some("source-generation-digest".into()),
            disproven: false,
            checked_by: None,
            words: None,
            pdf_target: Some(wenlan_types::pages::PdfCitationTarget {
                attachment_key: "attachment".into(),
                pdf_digest: "pdf-digest".into(),
                page: 3,
                quote: "evidence quote".into(),
            }),
            historical: true,
        }
    }

    #[test]
    fn a_change_that_moves_a_number_out_of_its_sentence_unchecks_it() {
        // An added full stop leaves "[1]" after the sentence it cites.
        let old = "First claim is long [1]. Second claim [2].";
        let new = "First claim is short. [1]. Second claim [2].";
        let records = [
            sentence_reference(1, 1, "file::first"),
            sentence_reference(2, 2, "file::second"),
        ];
        let carried = carry_citations_over_one_change(old, &records, new).unwrap();
        let status: Vec<&str> = carried.iter().map(|c| c.status.as_str()).collect();
        assert_eq!(status, ["unevaluated", "verified"]);
        assert!(carried[0].pdf_target.is_none() && carried[1].pdf_target.is_some());
    }

    #[test]
    fn sentence_reference_retention_reindexes_and_preserves_source_state() {
        let old_body = "First claim [7].\n\nSecond claim [8].";
        let old_citations = [
            sentence_reference(1, 7, "file::first"),
            sentence_reference(2, 8, "file::second"),
        ];
        let new_body = "New claim [9].\n\nFirst claim [7].\n\nSecond claim [8].";

        let retained = retain_unchanged_sentence_references(old_body, new_body, &old_citations);

        assert_eq!(retained.len(), 2);
        assert_eq!((retained[0].occurrence, retained[0].marker), (2, 7));
        assert_eq!((retained[1].occurrence, retained[1].marker), (3, 8));
        for (new, old) in retained.iter().zip(old_citations.iter()) {
            assert_eq!(new.locator, old.locator);
            assert_eq!(new.status, "verified");
            assert_eq!(new.cited_version, old.cited_version);
            assert_eq!(new.cited_digest, old.cited_digest);
            assert_eq!(new.historical, old.historical);
            assert_eq!(new.pdf_target, old.pdf_target);
        }
        let edited_again = "New claim revised [9].\n\nFirst claim [7].\n\nSecond claim [8].";
        let kept_again = retain_unchanged_sentence_references(new_body, edited_again, &retained);
        assert_eq!(
            kept_again
                .iter()
                .map(|citation| citation.occurrence)
                .collect::<Vec<_>>(),
            vec![2, 3]
        );
    }

    #[test]
    fn sentence_reference_retention_rejects_changed_or_ambiguous_units() {
        let old_body = "A claim [1].";
        let citations = [sentence_reference(1, 1, "file::claim")];
        assert!(
            retain_unchanged_sentence_references(old_body, "A changed claim [1].", &citations)
                .is_empty()
        );
        assert!(retain_unchanged_sentence_references(
            old_body,
            "A claim [1].\n\nA claim [1].",
            &citations
        )
        .is_empty());
    }

    #[test]
    fn member_projection_strips_markers_without_reformatting_unrelated_text() {
        assert_eq!(
            strip_member_citation_markers("  Claim [1]  stays.\n\nNext.[2]  "),
            "  Claim  stays.\n\nNext.  "
        );
        assert_eq!(
            strip_member_citation_markers("A  wide gap."),
            "A  wide gap."
        );
    }

    #[test]
    fn member_projection_write_restores_only_unique_unchanged_sentence_markers() {
        let old = "First cited claim.[7]\n\nSecond cited claim.[8]";
        let citations = [
            sentence_reference(1, 7, "file::first"),
            sentence_reference(2, 8, "file::second"),
        ];
        let (restored, retained) = restore_unchanged_member_sentence_markers(
            old,
            "A new claim.\n\nFirst cited claim.\n\nSecond cited claim.",
            &citations,
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            restored,
            "A new claim.\n\nFirst cited claim.[7]\n\nSecond cited claim.[8]"
        );
        assert_eq!(
            retained
                .iter()
                .map(|c| c.locator.as_str())
                .collect::<Vec<_>>(),
            ["file::first", "file::second"]
        );
        assert_eq!(
            retained.iter().map(|c| c.occurrence).collect::<Vec<_>>(),
            [1, 2]
        );
        assert!(retained
            .iter()
            .all(|c| c.status == "verified" && c.pdf_target.is_some()));

        let (restored, retained) = restore_unchanged_member_sentence_markers(
            "First cited claim [7].\n\nUnbound [9].\n\nSecond cited claim [8].",
            "A member's new claim [7].\n\nFirst cited claim.\n\nSecond cited claim.",
            &[
                sentence_reference(1, 7, "file::first"),
                sentence_reference(3, 8, "file::second"),
            ],
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            restored,
            "A member's new claim [7].\n\nFirst cited claim [7].\n\nSecond cited claim [8]."
        );
        assert_eq!(
            retained.iter().map(|c| c.occurrence).collect::<Vec<_>>(),
            [2, 3]
        );

        // A member may wrap the old prose in code. Its old citation cannot
        // survive there as a record for a marker the parser no longer sees.
        assert!(restore_unchanged_member_sentence_markers(
            "First cited claim.[7]",
            "~~~\n\nFirst cited claim.\n\n~~~",
            &[sentence_reference(1, 7, "file::first")],
        )
        .unwrap()
        .is_none());

        // Duplicating cited prose or moving a matched paragraph would make
        // the sentence-to-source mapping a guess, so the save is refused.
        for projected in [
            "First cited claim.\n\nFirst cited claim.",
            "Second cited claim.\n\nFirst cited claim.",
            "First cited claim. First cited claim.\n\nSecond cited claim.",
        ] {
            assert!(
                matches!(
                    restore_unchanged_member_sentence_markers(old, projected, &citations),
                    Err(WenlanError::Conflict(message)) if message == MEMBER_CITATION_CONFLICT
                ),
                "{projected}"
            );
        }

        // A repeated sentence keeps its source when its paragraph is unchanged.
        let (restored, retained) = restore_unchanged_member_sentence_markers(
            "A. Same.[1]\n\nEdit me.\n\nB. Same.[2]",
            "A. Same.\n\nEdited.\n\nB. Same.",
            &[
                sentence_reference(1, 1, "file::a"),
                sentence_reference(2, 2, "file::b"),
            ],
        )
        .unwrap()
        .unwrap();
        assert_eq!(restored, "A. Same.[1]\n\nEdited.\n\nB. Same.[2]");
        assert_eq!(retained.len(), 2);

        // A cited sentence the member reworded loses its source.
        let (restored, retained) = restore_unchanged_member_sentence_markers(
            old,
            "First cited claim, reworded.\n\nSecond cited claim.",
            &citations,
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            restored,
            "First cited claim, reworded.\n\nSecond cited claim.[8]"
        );
        assert_eq!(retained.len(), 1);
        assert_eq!(retained[0].occurrence, 1);
    }

    /// A refusal names the unreadable sources by position and the kind of
    /// target, and nothing about what the memory holds or where it lives.
    #[test]
    fn a_source_read_refusal_names_positions_and_target_only() {
        use crate::read_scope::ReadScope;
        let unfiled = refusal_for_positions(&[2, 4], &ReadScope::Uncategorized).unwrap();
        assert!(
            unfiled.starts_with("source_read_refused: positions=2,4 target=unfiled;"),
            "{unfiled}"
        );
        let space = refusal_for_positions(&[2, 4], &ReadScope::Space("secret".into())).unwrap();
        assert!(space.contains("target=space;"), "{space}");
        assert!(!space.contains("secret"), "{space}");
        assert_eq!(refusal_for_positions(&[], &ReadScope::Global), None);
    }

    use super::*;

    fn manual_reference_fixture() -> (&'static str, Vec<PageCitation>) {
        let body = "Reading notes.\n\nRetrieval improves grounding [1]. Evaluation catches errors [2].\n\nMy interview plan.";
        let citations = (1..=2)
            .map(|marker| PageCitation {
                occurrence: marker,
                marker,
                source_kind: "memory".into(),
                locator: format!("zotero::paper-{marker}"),
                score: 1.0,
                status: "verified".into(),
                scope: "sentence".into(),
                cited_version: Some(7),
                cited_digest: Some(format!("historical-digest-{marker}")),
                disproven: false,
                checked_by: None,
                words: None,
                historical: false,
                pdf_target: None,
            })
            .collect();
        (body, citations)
    }

    #[test]
    fn manual_edit_with_deleted_marker_keeps_other_41_reference_targets() {
        // Marker order from the saved native v8 page, including repetitions.
        let markers = [
            1, 2, 3, 4, 5, 6, 8, 7, 9, 13, 17, 18, 10, 12, 14, 16, 19, 21, 11, 15, 20, 2, 5, 10, 4,
            11, 21, 16, 19, 20, 10, 21, 21, 4, 11, 10, 21, 10, 21, 4, 12, 11,
        ];
        let body = markers
            .iter()
            .enumerate()
            .map(|(i, marker)| format!("Study paragraph {i} has a claim [{marker}]."))
            .collect::<Vec<_>>()
            .join("\n\n");
        let citations = markers
            .iter()
            .enumerate()
            .map(|(i, marker)| PageCitation {
                occurrence: i as u32 + 1,
                marker: *marker,
                source_kind: "memory".into(),
                locator: format!("paper-{marker}"),
                score: 0.8,
                status: "verified".into(),
                scope: "sentence".into(),
                cited_version: Some(7),
                cited_digest: Some(format!("digest-{marker}")),
                disproven: false,
                checked_by: None,
                words: None,
                historical: false,
                pdf_target: Some(wenlan_types::pages::PdfCitationTarget {
                    attachment_key: "ATTACH01".into(),
                    pdf_digest: "a".repeat(64),
                    page: i as u32 + 1,
                    quote: format!("quote {i}"),
                }),
            })
            .collect::<Vec<_>>();
        let edited = body
            .replace(
                "Study paragraph 8 has a claim [9].",
                "Study paragraph 8 was revised.",
            )
            .replace(
                "Study paragraph 9 has a claim [13].",
                "Study paragraph 9 now says something different [13].",
            );
        let retained = retain_unchanged_manual_references(&body, &edited, &citations)
            .expect("remaining citations should stay navigable");
        assert_eq!(retained.len(), 41);
        assert_eq!((retained[8].occurrence, retained[8].marker), (9, 13));
        assert_eq!(retained[8].locator, "paper-13");
        assert!(retained[8].pdf_target.is_none());
        assert_eq!(retained[9].pdf_target, citations[10].pdf_target);
        assert!(retained
            .iter()
            .all(|c| c.status == "unevaluated" && c.score == 0.0));
    }

    #[test]
    fn manual_reference_retention_keeps_complete_targets_but_never_verification() {
        let (body, mut citations) = manual_reference_fixture();
        citations[0].disproven = true;
        citations[0].pdf_target = Some(wenlan_types::pages::PdfCitationTarget {
            attachment_key: "ATTACH01".into(),
            pdf_digest: "a".repeat(64),
            page: 1,
            quote: "Original evidence".into(),
        });
        for (case, edited) in [
            format!("{body}\n\nA new interview question."),
            body.replace("My interview plan.", "My revised interview plan."),
            body.replace("improves", "harms"),
        ]
        .into_iter()
        .enumerate()
        {
            let retained = retain_unchanged_manual_references(body, &edited, &citations).unwrap();
            assert_eq!(retained.len(), 2);
            for (old, new) in citations.iter().zip(retained) {
                assert_eq!((new.occurrence, new.marker), (old.occurrence, old.marker));
                assert_eq!(new.locator, old.locator);
                assert_eq!(new.source_kind, old.source_kind);
                assert_eq!(new.cited_version, old.cited_version);
                assert_eq!(new.cited_digest, old.cited_digest);
                assert_eq!(new.status, "unevaluated");
                assert_eq!(new.score, 0.0);
                assert!(!new.disproven);
                if old.occurrence == 1 && case < 2 {
                    assert_eq!(new.pdf_target, old.pdf_target);
                } else {
                    assert!(new.pdf_target.is_none());
                }
            }
        }
    }

    #[test]
    fn manual_reference_retention_refuses_changed_markers_and_ambiguous_maps() {
        let (body, citations) = manual_reference_fixture();
        for edited in [body.replace("[1]", "[01]"), body.replace("[1]", "[3]")] {
            assert!(retain_unchanged_manual_references(body, &edited, &citations).is_none());
        }
        for edited in [
            body.replace("[1]", "[2]"),
            body.replace("[1]", ""),
            format!("{body}\n\nNew claim [1]."),
        ] {
            assert!(retain_unchanged_manual_references(body, &edited, &citations).is_some());
        }
        for variant in 0..5 {
            let mut invalid = citations.clone();
            match variant {
                0 => {
                    invalid.pop();
                }
                1 => invalid[1].occurrence = 1,
                2 => invalid[1].marker = 1,
                3 => invalid[0].cited_version = None,
                _ => invalid[0].cited_digest = None,
            }
            assert!(retain_unchanged_manual_references(
                body,
                &format!("{body}\n\nNote."),
                &invalid
            )
            .is_none());
        }
    }

    #[test]
    fn manual_reference_retention_fails_closed_for_duplicate_paragraphs_and_generation_conflicts() {
        let (body, mut citations) = manual_reference_fixture();
        citations[0].pdf_target = Some(wenlan_types::pages::PdfCitationTarget {
            attachment_key: "ATTACH01".into(),
            pdf_digest: "a".repeat(64),
            page: 1,
            quote: "evidence".into(),
        });
        let duplicate = format!("{body}\n\n{body}");
        let mut doubled = citations.clone();
        doubled.extend(citations.iter().cloned().map(|mut c| {
            c.occurrence += 2;
            c
        }));
        let retained =
            retain_unchanged_manual_references(&duplicate, &duplicate, &doubled).unwrap();
        assert!(retained
            .iter()
            .all(|c| c.pdf_target.is_none() && c.status == "unevaluated"));
        doubled[2].cited_digest = Some("different-generation".into());
        assert!(retain_unchanged_manual_references(&duplicate, &duplicate, &doubled).is_none());
    }

    /// A corrected sentence and one that still cites the replaced decision
    /// share a number (UX-HAND-7).
    #[test]
    fn a_persons_edit_keeps_each_source_of_a_shared_number() {
        let (_, fixture) = manual_reference_fixture();
        let body = "Launch is in April [1]. Tickets are fre [1]. Tea is hot [1].";
        let records: Vec<PageCitation> = ["april", "march", "march"]
            .into_iter()
            .zip(1..)
            .map(|(locator, occurrence)| PageCitation {
                occurrence,
                marker: 1,
                locator: locator.into(),
                ..fixture[0].clone()
            })
            .collect();
        let kept = |edited: &str| {
            retain_unchanged_manual_references(body, edited, &records).map(|kept| {
                assert!(kept.iter().all(|c| c.status == "unevaluated"));
                kept.into_iter().map(|c| c.locator).collect::<Vec<_>>()
            })
        };

        let typo = kept(&body.replace("fre ", "free "));
        assert_eq!(typo.unwrap(), ["april", "march", "march"]);
        let removed = kept("Tea is hot [1]. Launch is in April [1].");
        assert_eq!(removed.unwrap(), ["march", "april"]);
        assert!(kept("Launch is in April [1]. Something new [1].").is_none());
        let moved = "Tickets are free [1]. Launch is in April [1]. Tea is hot [1].";
        assert!(
            kept(moved).is_none(),
            "nothing says what the first one cites"
        );
        let swapped = "Tickets are free [1]. Launch comes in April [1]. Tea is hot [1].";
        assert!(kept(swapped).is_none(), "nor when both were reworded too");
        let alike = "Launch is in April [1]. Tea is hot [1]. Tea is hot [1].";
        assert!(kept(alike).is_none(), "nor which of two alike is which");
    }

    #[test]
    fn manual_reference_retention_preserves_exact_mixed_generations_only() {
        let (body, citations) = manual_reference_fixture();
        let second = body.replace("[1]", "[2]");
        let original = format!("{body}\n\n{second}");
        let mut records = citations.clone();
        records.extend(citations.iter().cloned().map(|mut c| {
            c.occurrence += 2;
            c.marker = 2;
            c.locator = citations[1].locator.clone();
            c.cited_digest = Some("older-generation".into());
            c
        }));
        // The two original [2] records have different generations but each
        // belongs to an exact unique paragraph in the updated body.
        let retained = retain_unchanged_manual_references(
            &original,
            &format!("{original}\n\nA note."),
            &records,
        )
        .unwrap();
        assert_eq!(
            retained.iter().map(|c| &c.cited_digest).collect::<Vec<_>>(),
            records.iter().map(|c| &c.cited_digest).collect::<Vec<_>>()
        );
        assert!(retained.iter().all(|c| c.status == "unevaluated"));
        assert!(retain_unchanged_manual_references(
            &original,
            &format!("{original}\n\nNew claim [2]."),
            &records
        )
        .is_none());
    }

    fn srcs() -> Vec<NumberedSource> {
        vec![
            NumberedSource {
                index: 1,
                source_kind: "memory".into(),
                locator: "mem_a".into(),
                text: "The daemon binds to port 7878 by default".into(),
            },
            NumberedSource {
                index: 2,
                source_kind: "memory".into(),
                locator: "mem_b".into(),
                text: "FastEmbed uses BGE-Base embeddings with 768 dimensions".into(),
            },
        ]
    }

    #[test]
    fn resolves_page_evidence_source_kind_from_source_row_shape() {
        let cases = [
            (
                "folder document",
                "memory",
                Some("folder"),
                "notes::/Users/lucian/Notes/report.pdf",
                "external_file",
            ),
            (
                "webpage capture",
                "webpage",
                None,
                "https://example.com/research",
                "external_url",
            ),
            (
                "authored source",
                "authored",
                None,
                "page_manual_summary",
                "authored",
            ),
            (
                "plain memory",
                "memory",
                Some("claude-code"),
                "mem_plain",
                "memory",
            ),
        ];

        for (label, source, source_agent, source_id, expected) in cases {
            assert_eq!(
                resolve_page_evidence_source_kind(source, source_agent, source_id),
                expected,
                "{label}"
            );
        }
    }

    #[test]
    fn numbered_block_format() {
        let b = build_numbered_block(&srcs());
        assert!(b.starts_with("[1] The daemon"));
        assert!(b.contains("\n\n[2] FastEmbed"));
    }

    #[test]
    fn full_numbered_block_delimits_complete_sources_and_allowed_ids() {
        let numbered = srcs();
        let b = build_numbered_block_full(&numbered);
        assert!(b.starts_with("Available citation IDs: [1], [2]."));
        for source in &numbered {
            let start = format!("--- BEGIN SOURCE [{}] ---\n", source.index);
            let end = format!("\n--- END SOURCE [{}] ---", source.index);
            assert!(b.contains(&start));
            assert!(b.contains(&source.text));
            assert!(b.contains(&end));
        }
        assert!(
            b.find("--- BEGIN SOURCE [1] ---").unwrap()
                < b.find("--- BEGIN SOURCE [2] ---").unwrap()
        );
    }

    #[test]
    fn verified_claim_gets_citation() {
        let body = "The daemon binds to port 7878 by default.[1] Unrelated hallucinated claim about quantum computing.[2]";
        let (out, cites, stats) = process_citation_output(body, &srcs());
        assert_eq!(out, body); // in-range markers stay in the body
        assert_eq!(cites.len(), 2);
        assert_eq!(cites[0].status, "verified");
        assert_eq!(cites[0].locator, "mem_a");
        assert_eq!(cites[1].status, "unverified");
        assert_eq!(stats.verified, 1);
        assert_eq!(stats.unverified, 1);
    }

    #[test]
    fn ux_who_5_a_weak_source_cited_beside_a_strong_one_is_not_verified() {
        // [1] says the claim; [2] is about something else. The sentence is
        // supported, but [2] must not borrow [1]'s verdict.
        let body = "The daemon binds to port 7878 by default.[1][2]";
        let (_, cites, stats) = process_citation_output(body, &srcs());
        assert_eq!(cites.len(), 2);
        assert_eq!(cites[0].status, "verified");
        assert_eq!(cites[1].status, "unverified");
        assert!(cites[1].score < 0.5);
        assert_eq!((stats.verified, stats.unverified), (1, 1));
    }

    #[test]
    fn ux_who_5_sources_that_support_a_claim_only_together_both_stay_verified() {
        // Each source carries about half the claim plus unrelated text, so
        // neither reaches the floor alone; together they do. Both are needed.
        let sources = vec![
            NumberedSource {
                index: 1,
                source_kind: "memory".into(),
                locator: "mem_daemon".into(),
                text: "daemon listens loopback port; unrelated notes about gardening tomatoes watering schedules compost mulch seedlings".into(),
            },
            NumberedSource {
                index: 2,
                source_kind: "memory".into(),
                locator: "mem_embed".into(),
                text: "fastembed loads bge base; unrelated notes about cycling routes mountains weather tires helmets bottles".into(),
            },
        ];
        let body = "The daemon listens on loopback port 7878 and fastembed loads bge base vectors quickly offline.[1][2]";
        let (_, cites, _) = process_citation_output(body, &sources);
        assert!(
            cites.iter().all(|c| c.score < 0.5),
            "fixture must need both sources: {cites:?}"
        );
        assert!(
            cites.iter().all(|c| c.status == "verified"),
            "each is needed for the claim: {cites:?}"
        );
    }

    #[test]
    fn marker_after_sentence_cannot_verify_an_empty_span() {
        let (_, citations, stats) =
            process_citation_output("The moon is made of green cheese. [1]", &srcs());
        assert_eq!(stats.verified, 0);
        assert_eq!(citations[0].status, "unverified");
        let (_, _, supported) =
            process_citation_output("The daemon binds to port 7878 by default. [1]", &srcs());
        assert_eq!(supported.verified, 1);
    }

    #[test]
    fn out_of_range_marker_stripped() {
        let body = "A claim.[7] Another about the daemon port 7878 binding default.[1]";
        let (out, cites, stats) = process_citation_output(body, &srcs());
        assert!(!out.contains("[7]"));
        assert!(out.contains("[1]"));
        assert_eq!(cites.len(), 1);
        assert_eq!(stats.stripped, 1);
    }

    #[test]
    fn ux_who_8_a_list_of_numbers_in_code_is_no_list_of_sources() {
        let body = "Ports are open.[1, 2] See `[3, 4]` there.\n\n\
                    ```toml\nports = [80, 443]  # nginx\nfirst = [ 80 ]\n```\n\nStill open.[ 2 ]";
        let sources = [1, 2].map(|index| NumberedSource {
            index,
            source_kind: "memory".into(),
            locator: format!("mem_{index}"),
            text: "Ports are open.".into(),
        });
        let (clean, cites, _) = process_citation_output(body, &sources);
        let kept = body.replace("[1, 2]", "[1][2]").replace("[ 2 ]", "[2]");
        assert_eq!(clean, kept);
        assert!(citations_line_up(&clean, &cites));
        assert_eq!(cites.len(), 3);
        // A mark on the closing fence is removed before reading the code range.
        let (clean, cites, _) =
            process_citation_output("~~~\ncode\n~~~[9]\n\nPorts are open.[1, 2]", &sources);
        assert_eq!(clean, "~~~\ncode\n~~~\n\nPorts are open.[1][2]");
        assert!(citations_line_up(&clean, &cites));
        assert_eq!(cites.len(), 2);
        for fence in ["~~~", "```"] {
            let body = format!("{fence}\ncode\n{fence}[1]\n\nPorts are open.[1]");
            let (clean, cites, _) = process_citation_output(&body, &sources);
            assert_eq!(
                clean,
                format!("{fence}\ncode\n{fence}\n\nPorts are open.[1]")
            );
            assert_eq!(cites.len(), 1);
        }
    }

    #[test]
    fn annotation_preserves_code_indexes_and_transplants_prose_citations() {
        let body = "Ports are open.\n\n```python\nfirst = [80, 443][0]\n```";
        let annotated = "Ports are open.[1]\n\n```python\nfirst = [80, 443][0]\n```";
        assert_eq!(
            transplant_markers(body, annotated).as_deref(),
            Some(annotated)
        );
        let (clean, citations, stats) = process_citation_output(annotated, &srcs());
        assert_eq!(clean, annotated);
        assert_eq!(citations.len(), 1);
        assert_eq!(stats.stripped, 0);
    }

    #[test]
    fn code_indexes_are_not_citations_in_writes_or_background_annotation() {
        let body = "The daemon binds to port 7878 by default.[1] See `x = arr[0]`.\n\n```python\nx = arr[0]\nvalues = [1]\n```\n\n    index = arr[0]";
        let (clean, citations, stats) = process_citation_output(body, &srcs()[..1]);
        assert_eq!(clean, body);
        assert_eq!(citations.len(), 1);
        assert_eq!(stats.stripped, 0);
        assert!(citations_line_up(body, &citations));
        assert_eq!(
            strip_member_citation_markers(body),
            body.replace(".[1]", ".")
        );
        assert_eq!(transplant_markers(body, body).as_deref(), Some(body));
    }

    #[test]
    fn malformed_markers_normalized() {
        let body = "The daemon binds port 7878 default.[ 1 ] Embeddings use BGE-Base 768 dimensions FastEmbed.[1,2]";
        let (out, cites, _s) = process_citation_output(body, &srcs());
        assert!(out.contains("default.[1]"));
        assert!(out.contains("[1][2]"));
        assert_eq!(cites.len(), 3);
    }

    #[test]
    fn reused_marker_gets_per_occurrence_status() {
        // Separate paragraphs so the second occurrence cannot inherit the
        // first paragraph's support via the paragraph-scope fallback.
        let body =
            "The daemon binds to port 7878 by default.[1]\n\nCompletely unrelated quantum claim.[1]";
        let (_o, cites, _s) = process_citation_output(body, &srcs());
        assert_eq!(cites.len(), 2);
        assert_eq!((cites[0].occurrence, &cites[0].status[..]), (1, "verified"));
        assert_eq!(cites[0].scope, "sentence");
        assert_eq!(
            (cites[1].occurrence, &cites[1].status[..]),
            (2, "unverified")
        );
        assert_eq!(cites[1].scope, "paragraph"); // both tiers tried, both failed
    }

    #[test]
    fn verbose_claim_verifies_via_source_coverage() {
        // Verbose synthesis: the sentence contains the WHOLE source fact plus
        // elaboration vocabulary that dilutes the claim-token direction below
        // the floor. The source-coverage direction (all source tokens present
        // in the span) verifies it.
        let body = "Specifically, the daemon binds to port 7878 by default, \
                    which reviewers consider a sensible hardening choice overall.[1]";
        let (_o, cites, _s) = process_citation_output(body, &srcs());
        assert_eq!(cites.len(), 1);
        assert_eq!(cites[0].status, "verified");
        assert_eq!(cites[0].scope, "sentence");
        assert!(cites[0].score >= 0.5);
    }

    #[test]
    fn late_passage_uses_the_same_word_boundaries_and_preserves_short_note_support() {
        let sources = srcs();
        let chunks = MemoryChunks::from([(
            "mem_b".into(),
            (
                "mem_b".into(),
                vec!["OAuth".into(), "OAuth登入Login".into()],
            ),
        )]);
        let (_, _, scores, verified) =
            claim_support("OAuth Login 登入", "", &sources[1..], &chunks);
        assert_eq!(scores, [1.0]);
        assert_eq!(verified, [true]);
        let claim = "Specifically, the daemon binds to port 7878 by default, which reviewers consider a sensible hardening choice overall.";
        let (_, _, _, verified) = claim_support(claim, claim, &sources, &chunks);
        assert_eq!(verified, [true, false]);
    }

    #[test]
    fn elaboration_sentence_verifies_at_paragraph_scope() {
        // Small models attach the marker to a paragraph's closing
        // elaboration sentence; the fact lives in the preceding sentence.
        // Sentence scope fails, the enclosing paragraph clears the floor.
        let body = "The daemon binds to port 7878 by default. \
                    This binding reduces exposure.[1]";
        let (_o, cites, _s) = process_citation_output(body, &srcs());
        assert_eq!(cites.len(), 1);
        assert_eq!(cites[0].status, "verified");
        assert_eq!(cites[0].scope, "paragraph");
        assert!(cites[0].score >= 0.5);
    }

    #[test]
    fn multi_marker_claim_verified_against_union() {
        // Claim draws half its tokens from each source: the claim-token
        // direction fails each source alone but passes the union.
        let body = "The daemon port 7878 uses BGE-Base embeddings with 768 dimensions.[1][2]";
        let (_o, cites, _s) = process_citation_output(body, &srcs());
        assert!(cites.iter().all(|c| c.status == "verified"));
        assert!(cites.iter().all(|c| c.score > 0.0)); // per-source audit scores populated
    }

    #[test]
    fn strip_markers_removes_all() {
        assert_eq!(
            strip_markers("Claim one.[1] Claim two.[12]"),
            "Claim one. Claim two."
        );
        assert_eq!(strip_markers("No markers here."), "No markers here.");
    }

    #[test]
    fn zero_markers_yields_empty_records() {
        let (out, cites, stats) = process_citation_output("Plain body.", &srcs());
        assert_eq!(out, "Plain body.");
        assert!(cites.is_empty());
        assert_eq!(stats.verified + stats.unverified + stats.stripped, 0);
    }

    // -- Task 7: annotate-only backfill tick --

    use crate::llm_provider::{LlmBackend, LlmError, LlmProvider, MockProvider};
    use crate::prompts::PromptRegistry;
    use std::sync::Arc;
    use tokio::sync::Notify;

    struct BlockingCitationProvider {
        entered: Arc<Notify>,
        release: Arc<Notify>,
        response: String,
    }

    #[async_trait::async_trait]
    impl LlmProvider for BlockingCitationProvider {
        async fn generate(&self, _request: LlmRequest) -> Result<String, LlmError> {
            self.entered.notify_one();
            self.release.notified().await;
            Ok(self.response.clone())
        }

        fn is_available(&self) -> bool {
            true
        }

        fn name(&self) -> &str {
            "blocking-citation"
        }

        fn backend(&self) -> LlmBackend {
            LlmBackend::OnDevice
        }

        fn kind(&self) -> &'static str {
            "test"
        }
    }

    /// Insert a bare `memories` row so `get_memories_by_source_ids` can find it.
    /// Mirrors the raw-insert pattern used by `synthesis::distill` tests.
    async fn insert_test_memory(db: &crate::db::MemoryDB, source_id: &str, content: &str) {
        insert_test_memory_with_agent(db, source_id, content, "claude-code").await;
    }

    async fn insert_test_memory_with_agent(
        db: &crate::db::MemoryDB,
        source_id: &str,
        content: &str,
        source_agent: &str,
    ) {
        let now_ts = chrono::Utc::now().timestamp();
        let conn = db.test_primary_session().await;
        conn.execute(
            "INSERT INTO memories (id, source_id, title, content, chunk_index, chunk_type, memory_type, source_agent, created_at, last_modified, confirmed, stability, source) \
             VALUES (?1, ?1, ?1, ?2, 0, 'text', 'fact', ?3, ?4, ?4, 1, 'confirmed', 'memory')",
            libsql::params![
                source_id.to_string(),
                content.to_string(),
                source_agent.to_string(),
                now_ts
            ],
        )
        .await
        .unwrap();
    }

    const BACKFILL_BODY: &str = "The daemon binds to port 7878 by default.";
    const BACKFILL_MEM_CONTENT: &str = "The daemon binds to port 7878 by default";

    async fn incarnation_of(db: &crate::db::MemoryDB, page_id: &str) -> String {
        db.try_get_page_fence(page_id)
            .await
            .unwrap()
            .expect("page exists")
            .incarnation
    }

    async fn seed_backfill_page(db: &crate::db::MemoryDB, page_id: &str, with_evidence: bool) {
        let now = chrono::Utc::now().to_rfc3339();
        db.insert_page(page_id, "T", None, BACKFILL_BODY, None, None, &[], &now)
            .await
            .unwrap();
        if with_evidence {
            insert_test_memory(db, "mem_a", BACKFILL_MEM_CONTENT).await;
            db.link_page_evidence(page_id, "memory", Some("mem_a"), None, "test")
                .await
                .unwrap();
        }
    }

    #[tokio::test]
    async fn backfill_happy_path_saves_citations_body_unchanged_prose() {
        let (db, _dir) = crate::db::tests::test_db().await;
        seed_backfill_page(&db, "p_happy", true).await;

        let annotated = format!("{BACKFILL_BODY}[1]");
        let llm: Arc<dyn LlmProvider> = Arc::new(MockProvider::new(&annotated));
        let prompts = PromptRegistry::default();

        run_citation_backfill_tick(&db, &llm, &prompts)
            .await
            .unwrap();

        let page = db.get_page("p_happy").await.unwrap().unwrap();
        assert_eq!(page.content, annotated, "annotated body should be saved");
        assert_eq!(page.citations.len(), 1, "citations: {:?}", page.citations);
        assert!(page.citations[0].shares_words());
        assert!(
            !db.get_pages_missing_citations(10)
                .await
                .unwrap()
                .contains(&"p_happy".to_string()),
            "page should no longer be citations-missing"
        );
    }

    /// An annotated page's file follows the database, so the page is not
    /// left a version behind its file (it would then refuse a rename as
    /// holding unsynced edits).
    #[tokio::test]
    async fn backfill_writes_the_annotated_page_file() {
        let (db, _dir) = crate::db::tests::test_db().await;
        let knowledge = tempfile::TempDir::new().unwrap();
        seed_backfill_page(&db, "p_file", true).await;
        let projection = crate::export::knowledge::KnowledgeProjectionWrite::new(
            knowledge.path().to_path_buf(),
            &db,
        );
        let before = db.get_page("p_file").await.unwrap().unwrap();
        let filename = projection
            .write_page_gated(&db, &before)
            .await
            .unwrap()
            .expect("a fresh page is projected");
        drop(projection);

        let annotated = format!("{BACKFILL_BODY}[1]");
        let llm: Arc<dyn LlmProvider> = Arc::new(MockProvider::new(&annotated));
        run_citation_backfill_slice_projected(
            &db,
            &llm,
            &PromptRegistry::default(),
            Some(knowledge.path()),
        )
        .await
        .unwrap();

        let after = db.get_page("p_file").await.unwrap().unwrap();
        assert_eq!(after.version, before.version + 1);
        let file = std::fs::read_to_string(knowledge.path().join(&filename)).unwrap();
        assert_eq!(
            file,
            crate::export::knowledge::render_markdown_for(&after),
            "the file must hold the annotated version"
        );
    }

    struct TimeoutCapturingProvider {
        response: String,
        timeouts: std::sync::Mutex<Vec<Option<u64>>>,
    }

    #[async_trait::async_trait]
    impl LlmProvider for TimeoutCapturingProvider {
        async fn generate(&self, request: LlmRequest) -> Result<String, LlmError> {
            self.timeouts.lock().unwrap().push(request.timeout_secs);
            Ok(self.response.clone())
        }

        fn is_available(&self) -> bool {
            true
        }

        fn name(&self) -> &str {
            "timeout-capturing"
        }

        fn backend(&self) -> LlmBackend {
            LlmBackend::OnDevice
        }

        fn kind(&self) -> &'static str {
            "test"
        }
    }

    /// The annotate answer is the whole page, which a 9B model cannot write
    /// within the runtime's 30 s default, so the request carries its own
    /// budget.
    #[tokio::test]
    async fn backfill_annotate_carries_the_page_output_timeout() {
        let (db, _dir) = crate::db::tests::test_db().await;
        seed_backfill_page(&db, "p_timeout", true).await;
        let provider = Arc::new(TimeoutCapturingProvider {
            response: format!("{BACKFILL_BODY}[1]"),
            timeouts: std::sync::Mutex::new(Vec::new()),
        });
        let llm: Arc<dyn LlmProvider> = provider.clone();
        run_citation_backfill_tick(&db, &llm, &PromptRegistry::default())
            .await
            .unwrap();
        assert_eq!(
            *provider.timeouts.lock().unwrap(),
            vec![Some(crate::llm_provider::PAGE_OUTPUT_TIMEOUT_SECS)]
        );
    }

    /// Pages that gave up only on model timeouts get one more round, once;
    /// a give-up for another reason, or one a later write superseded, stays.
    #[tokio::test]
    async fn timeout_give_ups_are_re_armed_once() {
        let (db, _dir) = crate::db::tests::test_db().await;
        seed_backfill_page(&db, "p_timeout", true).await;
        for id in ["p_zero_markers", "p_timeout_then_edited"] {
            seed_backfill_page(&db, id, false).await;
            db.link_page_evidence(id, "memory", Some("mem_a"), None, "test")
                .await
                .unwrap();
        }
        let gave_up = |reason: &str| {
            serde_json::json!([{
                "version": 1, "at": 1, "edited_by": "citation_backfill",
                "citations_summary": format!("citation backfill gave up: {reason}"),
            }])
            .to_string()
        };
        let edited_after = serde_json::json!([
            {"version": 1, "at": 1, "edited_by": "citation_backfill",
             "citations_summary": "citation backfill gave up: provider error after 3 attempts"},
            {"version": 2, "at": 2, "edited_by": "fs_edit"},
        ])
        .to_string();
        let conn = db.test_primary_session().await;
        for (id, changelog) in [
            ("p_timeout", gave_up("provider error after 3 attempts")),
            ("p_zero_markers", gave_up("zero markers after 3 attempts")),
            ("p_timeout_then_edited", edited_after),
        ] {
            conn.execute(
                "UPDATE pages SET citations = '[]', changelog = ?2 WHERE id = ?1",
                libsql::params![id, changelog],
            )
            .await
            .unwrap();
        }
        drop(conn);

        assert_eq!(db.rearm_citation_timeouts_once().await.unwrap(), 1);
        let missing = db.get_pages_missing_citations(10).await.unwrap();
        assert!(missing.contains(&"p_timeout".to_string()));
        assert!(!missing.contains(&"p_zero_markers".to_string()));
        assert!(!missing.contains(&"p_timeout_then_edited".to_string()));

        let conn = db.test_primary_session().await;
        conn.execute(
            "UPDATE pages SET citations = '[]' WHERE id = 'p_timeout'",
            (),
        )
        .await
        .unwrap();
        drop(conn);
        assert_eq!(
            db.rearm_citation_timeouts_once().await.unwrap(),
            0,
            "the re-arm runs once per database"
        );
    }

    struct RequestCapturingProvider {
        requests: std::sync::Mutex<Vec<LlmRequest>>,
    }

    #[async_trait::async_trait]
    impl LlmProvider for RequestCapturingProvider {
        async fn generate(&self, request: LlmRequest) -> Result<String, LlmError> {
            self.requests.lock().unwrap().push(request);
            Ok(String::new())
        }

        fn is_available(&self) -> bool {
            true
        }

        fn name(&self) -> &str {
            "request-capturing"
        }

        fn backend(&self) -> LlmBackend {
            LlmBackend::OnDevice
        }

        fn kind(&self) -> &'static str {
            "test"
        }
    }

    fn capturing() -> Arc<RequestCapturingProvider> {
        Arc::new(RequestCapturingProvider {
            requests: std::sync::Mutex::new(Vec::new()),
        })
    }

    /// A page with far more sources than fit beside it gets the sources
    /// closest to its text, within the model's window, instead of a prompt
    /// the engine has to cut (heat test 2026-11-04: 37k tokens into 6k).
    #[tokio::test]
    async fn backfill_sends_only_the_sources_that_fit_the_window() {
        let (db, _dir) = crate::db::tests::test_db().await;
        let now = chrono::Utc::now().to_rfc3339();
        db.insert_page("p_many", "T", None, BACKFILL_BODY, None, None, &[], &now)
            .await
            .unwrap();
        let filler = "Gardening notes about tomatoes and watering schedules. ".repeat(14);
        for i in 0..40 {
            let id = format!("mem_filler_{i:02}");
            insert_test_memory(&db, &id, &filler).await;
            db.link_page_evidence("p_many", "memory", Some(&id), None, "test")
                .await
                .unwrap();
        }
        insert_test_memory(&db, "mem_port", BACKFILL_MEM_CONTENT).await;
        db.link_page_evidence("p_many", "memory", Some("mem_port"), None, "test")
            .await
            .unwrap();

        let provider = capturing();
        let llm: Arc<dyn LlmProvider> = provider.clone();
        let prompts = PromptRegistry::default();
        run_citation_backfill_tick(&db, &llm, &prompts)
            .await
            .unwrap();

        let requests = provider.requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        let request = &requests[0];
        let prompt_tokens = estimate_annotate_tokens(&prompts.annotate_citations)
            + estimate_annotate_tokens(&request.user_prompt);
        assert!(
            prompt_tokens + request.max_tokens as usize <= llm.context_size() as usize,
            "prompt {prompt_tokens} + output {} must fit the window",
            request.max_tokens
        );
        assert!(
            request.user_prompt.contains(BACKFILL_MEM_CONTENT),
            "the source that matches the page is kept"
        );
        let sent = request.user_prompt.matches("] Gardening notes").count();
        assert!(sent > 0 && sent < 40, "{sent} filler sources sent");
    }

    /// A page the model cannot write back inside its window is given up
    /// without spending a model turn or an attempt.
    #[tokio::test]
    async fn backfill_gives_up_on_a_page_too_long_for_the_model_without_a_call() {
        let (db, _dir) = crate::db::tests::test_db().await;
        let now = chrono::Utc::now().to_rfc3339();
        let body = "The daemon binds to port 7878 by default. ".repeat(800);
        db.insert_page("p_long", "T", None, &body, None, None, &[], &now)
            .await
            .unwrap();
        insert_test_memory(&db, "mem_a", BACKFILL_MEM_CONTENT).await;
        db.link_page_evidence("p_long", "memory", Some("mem_a"), None, "test")
            .await
            .unwrap();

        let provider = capturing();
        let llm: Arc<dyn LlmProvider> = provider.clone();
        run_citation_backfill_tick(&db, &llm, &PromptRegistry::default())
            .await
            .unwrap();

        assert!(provider.requests.lock().unwrap().is_empty());
        let page = db.get_page("p_long").await.unwrap().unwrap();
        assert_eq!(page.content, body, "body untouched");
        assert!(page.citations.is_empty());
        assert!(!db
            .get_pages_missing_citations(10)
            .await
            .unwrap()
            .contains(&"p_long".to_string()));
        assert_eq!(count_attempt_rows(&db, "p_long").await, 0);
    }

    #[test]
    fn transplanted_markers_keep_the_page_line_and_paragraph_breaks() {
        let original = "First claim signal.\n\nDefault is off.\n- item one\n- item two";
        let annotated = "First claim signal. [6] Default is off.[2] - item one - item two [1]";
        assert_eq!(
            transplant_markers(original, annotated).unwrap(),
            "First claim signal. [6]\n\nDefault is off.[2]\n- item one\n- item two [1]"
        );
        // Chinese text without spaces, and a marker the model spaced out.
        assert_eq!(
            transplant_markers("第一句。\n\n第二句。", "第一句。[ 1 ]第二句。[2]").unwrap(),
            "第一句。[1]\n\n第二句。[2]"
        );
        // Old markers in the page are replaced, not doubled.
        assert_eq!(
            transplant_markers("Claim one.[3]\nClaim two.", "Claim one.[1] Claim two.[2]").unwrap(),
            "Claim one.[1]\nClaim two.[2]"
        );
        // A changed word is refused.
        assert!(transplant_markers("Default is off.", "Default is on.[1]").is_none());
        assert!(transplant_markers("Default is off.", "Default is[1]").is_none());
    }

    /// Cleanup thread 2026-11-05: annotating "Threads Idea Scoring Rubric"
    /// merged two paragraphs because the model's copy, not the page, was
    /// saved.
    #[tokio::test]
    async fn backfill_keeps_paragraph_breaks_the_model_dropped() {
        let (db, _dir) = crate::db::tests::test_db().await;
        let now = chrono::Utc::now().to_rfc3339();
        let body = format!("{BACKFILL_BODY}\n\nIt stays local.");
        db.insert_page("p_paragraphs", "T", None, &body, None, None, &[], &now)
            .await
            .unwrap();
        insert_test_memory(&db, "mem_a", BACKFILL_MEM_CONTENT).await;
        db.link_page_evidence("p_paragraphs", "memory", Some("mem_a"), None, "test")
            .await
            .unwrap();
        let reply = format!("{BACKFILL_BODY} [1] It stays local.");
        let llm: Arc<dyn LlmProvider> = Arc::new(MockProvider::new(&reply));
        run_citation_backfill_tick(&db, &llm, &PromptRegistry::default())
            .await
            .unwrap();
        let page = db.get_page("p_paragraphs").await.unwrap().unwrap();
        assert_eq!(
            page.content,
            format!("{BACKFILL_BODY} [1]\n\nIt stays local.")
        );
        assert_eq!(page.citations.len(), 1);
    }

    #[test]
    fn picked_annotate_sources_prefer_the_page_words_and_renumber() {
        let source = |index: u32, text: &str| NumberedSource {
            index,
            source_kind: "memory".into(),
            locator: format!("m{index}"),
            text: text.into(),
        };
        let numbered = vec![
            source(1, "Tomatoes need water twice a week in summer."),
            source(2, "The daemon listens on port 7878."),
            source(3, "Basil grows well next to tomatoes."),
        ];
        let picked = pick_annotate_sources(numbered.clone(), "Daemon port 7878 settings.", 45);
        assert_eq!(picked.len(), 1);
        assert_eq!(picked[0].locator, "m2");
        assert_eq!(picked[0].index, 1);
        let all = pick_annotate_sources(numbered, "anything", 10_000);
        assert_eq!(all.len(), 3);
    }

    /// PR A: inserting `[N]` markers rewrites the body bytes, so a
    /// review-locked page is skipped before any model call and its body and
    /// `citations IS NULL` state stay as they were.
    #[tokio::test]
    async fn backfill_skips_a_review_locked_page_without_a_model_call() {
        let (db, _dir) = crate::db::tests::test_db().await;
        seed_backfill_page(&db, "p_locked", true).await;
        assert!(db.set_page_review_required("p_locked", true).await.unwrap());

        let annotated = format!("{BACKFILL_BODY}[1]");
        let mock = Arc::new(crate::llm_provider::SequencedMockProvider::new(vec![
            annotated.as_str(),
        ]));
        let llm: Arc<dyn LlmProvider> = mock.clone();
        let prompts = PromptRegistry::default();

        run_citation_backfill_tick(&db, &llm, &prompts)
            .await
            .unwrap();

        assert_eq!(mock.call_count(), 0, "a locked page spends no model call");
        let page = db.get_page("p_locked").await.unwrap().unwrap();
        assert_eq!(page.content, BACKFILL_BODY, "the locked body is unchanged");
        assert!(page.citations.is_empty());

        assert!(db
            .set_page_review_required("p_locked", false)
            .await
            .unwrap());
        assert!(
            db.get_pages_missing_citations(10)
                .await
                .unwrap()
                .contains(&"p_locked".to_string()),
            "unlocking re-arms the page for backfill"
        );
    }

    #[tokio::test]
    async fn citation_result_for_old_page_version_is_dropped() {
        let (db, _dir) = crate::db::tests::test_db().await;
        insert_test_memory(&db, "mem_citation_old", BACKFILL_MEM_CONTENT).await;
        insert_test_memory(&db, "mem_citation_new", "The current replacement source").await;
        let now = chrono::Utc::now().to_rfc3339();
        db.insert_page(
            "p_citation_cas",
            "T",
            None,
            BACKFILL_BODY,
            None,
            None,
            &["mem_citation_old"],
            &now,
        )
        .await
        .unwrap();

        let entered = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let llm: Arc<dyn LlmProvider> = Arc::new(BlockingCitationProvider {
            entered: entered.clone(),
            release: release.clone(),
            response: format!("{BACKFILL_BODY}[1]"),
        });
        let db = Arc::new(db);
        let task = {
            let db = db.clone();
            tokio::spawn(async move {
                run_citation_backfill_slice(&db, &llm, &PromptRegistry::default()).await
            })
        };

        entered.notified().await;
        db.update_page_content(
            "p_citation_cas",
            "The user replaced this Page while citation inference was running.",
            &["mem_citation_new"],
            "manual_edit",
        )
        .await
        .unwrap();
        release.notify_one();
        task.await.unwrap().unwrap();

        let page = db.get_page("p_citation_cas").await.unwrap().unwrap();
        assert_eq!(page.version, 2, "stale citation output must not commit");
        assert_eq!(
            page.content,
            "The user replaced this Page while citation inference was running."
        );
        assert_eq!(
            page.source_memory_ids,
            vec!["mem_citation_new".to_string()],
            "stale evidence must not be restored"
        );
    }

    #[tokio::test]
    async fn citation_result_is_dropped_when_page_is_archived() {
        let (db, _dir) = crate::db::tests::test_db().await;
        seed_backfill_page(&db, "p_citation_archived", true).await;
        let initial_version = db
            .get_page("p_citation_archived")
            .await
            .unwrap()
            .unwrap()
            .version;

        let entered = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let llm: Arc<dyn LlmProvider> = Arc::new(BlockingCitationProvider {
            entered: entered.clone(),
            release: release.clone(),
            response: format!("{BACKFILL_BODY}[1]"),
        });
        let db = Arc::new(db);
        let task = {
            let db = db.clone();
            tokio::spawn(async move {
                run_citation_backfill_slice(&db, &llm, &PromptRegistry::default()).await
            })
        };

        entered.notified().await;
        db.archive_page("p_citation_archived").await.unwrap();
        release.notify_one();
        task.await.unwrap().unwrap();

        let page = db.get_page("p_citation_archived").await.unwrap().unwrap();
        assert_eq!(page.status, "archived");
        assert_eq!(
            page.version,
            initial_version + 1,
            "archive must advance the Page generation"
        );
        assert_eq!(
            page.content, BACKFILL_BODY,
            "in-flight citation output must not rewrite an archived Page"
        );
        assert!(page.citations.is_empty());
    }

    /// Round-2 doc-citation-locator fix, widened (option 1, `citation_backfill`
    /// combined-fence caller): the annotate-success write now fences on BOTH
    /// `version` and `source_revision`
    /// (`try_update_page_content_with_changelog_at_versions`), closing the
    /// window a version-only CAS left open -- `link_page_source` re-arms a
    /// page (citations back to NULL, `source_revision` bumped) WITHOUT
    /// touching `version`, so a version-only CAS would still match and
    /// clobber the freshly re-armed page with a stale annotate result
    /// computed from evidence read before the attach.
    ///
    /// Unlike the give-up paths
    /// (`backfill_page_rearmed_by_link_page_source_after_giveup_is_annotated_
    /// next_slice`, which never call the LLM and so have no interposable
    /// await), the annotate-success path calls `LlmProvider::generate`,
    /// giving `BlockingCitationProvider` a real seam to race a live
    /// `link_page_source` attach against the in-flight write.
    #[tokio::test]
    async fn citation_result_for_stale_source_revision_is_dropped() {
        let (db, _dir) = crate::db::tests::test_db().await;
        seed_backfill_page(&db, "p_stale_source_rev", true).await;

        let entered = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let llm: Arc<dyn LlmProvider> = Arc::new(BlockingCitationProvider {
            entered: entered.clone(),
            release: release.clone(),
            response: format!("{BACKFILL_BODY}[1]"),
        });
        let db = Arc::new(db);
        let task = {
            let db = db.clone();
            tokio::spawn(async move {
                run_citation_backfill_slice(&db, &llm, &PromptRegistry::default()).await
            })
        };

        entered.notified().await;
        insert_test_memory(&db, "mem_stale_new", "A second source attached mid-flight").await;
        db.link_page_source("p_stale_source_rev", "mem_stale_new", "test")
            .await
            .unwrap();
        release.notify_one();
        task.await.unwrap().unwrap();

        let page = db.get_page("p_stale_source_rev").await.unwrap().unwrap();
        assert_eq!(
            page.content, BACKFILL_BODY,
            "stale annotate output computed before the source attach must not commit"
        );
        assert!(
            db.get_pages_missing_citations(10)
                .await
                .unwrap()
                .contains(&"p_stale_source_rev".to_string()),
            "the source attach must win: citations stay NULL, not overwritten by the stale write"
        );
        assert_eq!(
            page.source_memory_ids.len(),
            2,
            "the concurrently attached source must be preserved: {:?}",
            page.source_memory_ids
        );
        assert!(page.source_memory_ids.contains(&"mem_a".to_string()));
        assert!(page
            .source_memory_ids
            .contains(&"mem_stale_new".to_string()));

        // The very next slice must pick the page back up and annotate with
        // the new source visible -- proving the fence drops the stale write
        // without starving the page.
        let annotated = format!("{BACKFILL_BODY}[1][2]");
        let llm2: Arc<dyn LlmProvider> = Arc::new(MockProvider::new(&annotated));
        let selected2 = run_citation_backfill_slice(&db, &llm2, &PromptRegistry::default())
            .await
            .unwrap();
        assert_eq!(selected2, 1, "the next slice must select the re-armed page");
        let resolved = db.get_page("p_stale_source_rev").await.unwrap().unwrap();
        assert_eq!(
            resolved.citations.len(),
            2,
            "both sources must be cited once the page is annotated cleanly: {:?}",
            resolved.citations
        );
    }

    #[tokio::test]
    async fn ambient_backfill_slice_processes_at_most_one_page() {
        let (db, _dir) = crate::db::tests::test_db().await;
        let now = chrono::Utc::now().to_rfc3339();
        insert_test_memory(&db, "mem_slice", BACKFILL_MEM_CONTENT).await;
        for page_id in ["p_slice_a", "p_slice_b"] {
            db.insert_page(page_id, "T", None, BACKFILL_BODY, None, None, &[], &now)
                .await
                .unwrap();
            db.link_page_evidence(page_id, "memory", Some("mem_slice"), None, "test")
                .await
                .unwrap();
        }

        let annotated = format!("{BACKFILL_BODY}[1]");
        let llm: Arc<dyn LlmProvider> = Arc::new(MockProvider::new(&annotated));
        let prompts = PromptRegistry::default();

        let processed = run_citation_backfill_slice(&db, &llm, &prompts)
            .await
            .unwrap();
        assert_eq!(processed, 1);

        let remaining = db.get_pages_missing_citations(10).await.unwrap();
        assert_eq!(remaining.len(), 1, "one ambient turn processes one page");
    }

    #[tokio::test]
    async fn ambient_backfill_slice_reports_empty_backlog() {
        let (db, _dir) = crate::db::tests::test_db().await;
        let llm: Arc<dyn LlmProvider> = Arc::new(MockProvider::new("unused"));

        let processed = run_citation_backfill_slice(&db, &llm, &PromptRegistry::default())
            .await
            .unwrap();

        assert_eq!(processed, 0);
    }

    #[tokio::test]
    async fn backfill_preserves_external_file_source_kind() {
        let (db, _dir) = crate::db::tests::test_db().await;
        let page_id = "p_external_file";
        let source_id = "folder-notes::backfill.md";
        let now = chrono::Utc::now().to_rfc3339();
        db.insert_page(page_id, "T", None, BACKFILL_BODY, None, None, &[], &now)
            .await
            .unwrap();
        insert_test_memory_with_agent(&db, source_id, BACKFILL_MEM_CONTENT, "folder").await;
        db.link_page_evidence(page_id, "external_file", Some(source_id), None, "test")
            .await
            .unwrap();

        let annotated = format!("{BACKFILL_BODY}[1]");
        let llm: Arc<dyn LlmProvider> = Arc::new(MockProvider::new(&annotated));
        let prompts = PromptRegistry::default();

        run_citation_backfill_tick(&db, &llm, &prompts)
            .await
            .unwrap();

        let page = db.get_page(page_id).await.unwrap().unwrap();
        assert_eq!(page.citations.len(), 1, "citations: {:?}", page.citations);
        assert_eq!(page.citations[0].source_kind, "external_file");
        assert_eq!(page.citations[0].locator, source_id);
    }

    #[tokio::test]
    async fn backfill_guard_rejects_rewritten_prose_and_records_attempt() {
        let (db, _dir) = crate::db::tests::test_db().await;
        seed_backfill_page(&db, "p_guard", true).await;

        let rewritten = "A completely different sentence about something else.[1]";
        let llm: Arc<dyn LlmProvider> = Arc::new(MockProvider::new(rewritten));
        let prompts = PromptRegistry::default();

        run_citation_backfill_tick(&db, &llm, &prompts)
            .await
            .unwrap();

        let page = db.get_page("p_guard").await.unwrap().unwrap();
        assert_eq!(page.content, BACKFILL_BODY, "prose must never be rewritten");
        assert!(page.citations.is_empty());
        assert!(
            db.get_pages_missing_citations(10)
                .await
                .unwrap()
                .contains(&"p_guard".to_string()),
            "citations should still be NULL (not processed)"
        );
        let version = db.get_page("p_guard").await.unwrap().unwrap().version;
        let source_revision = db.get_page_source_revision("p_guard").await.unwrap();
        let attempts = db.get_app_metadata(&attempt_key("p_guard")).await.unwrap();
        assert_eq!(
            attempts.as_deref(),
            Some(
                format!(
                    "{}1",
                    attempt_generation(
                        &incarnation_of(&db, "p_guard").await,
                        version,
                        source_revision
                    )
                )
                .as_str()
            )
        );
    }

    #[tokio::test]
    async fn backfill_poison_pill_after_three_guard_rejections() {
        let (db, _dir) = crate::db::tests::test_db().await;
        seed_backfill_page(&db, "p_poison", true).await;

        let rewritten = "A completely different sentence about something else.[1]";
        let llm: Arc<dyn LlmProvider> = Arc::new(MockProvider::new(rewritten));
        let prompts = PromptRegistry::default();

        for _ in 0..3 {
            run_citation_backfill_tick(&db, &llm, &prompts)
                .await
                .unwrap();
        }

        let page = db.get_page("p_poison").await.unwrap().unwrap();
        assert_eq!(page.content, BACKFILL_BODY, "prose must never be rewritten");
        assert!(page.citations.is_empty());
        assert!(
            !db.get_pages_missing_citations(10)
                .await
                .unwrap()
                .contains(&"p_poison".to_string()),
            "citations should be '[]' (gave up), not NULL"
        );
        let log = db.get_page_changelog("p_poison").await.unwrap();
        assert!(
            log.contains("citation backfill gave up"),
            "changelog: {log}"
        );
        let attempts = db.get_app_metadata(&attempt_key("p_poison")).await.unwrap();
        assert_eq!(
            attempts, None,
            "a landed terminal write must delete the attempt row, not reset it to \"0\", so \
             app_metadata doesn't keep a dead row per drained generation"
        );
    }

    /// Whether an attempt-counter row exists for a page under the
    /// one-row-per-page scheme (`attempt_key`). Named for continuity with
    /// the per-generation-prefix COUNT this replaces; under the new scheme
    /// there is at most one row per page, so this can only ever be 0 or 1.
    async fn count_attempt_rows(db: &crate::db::MemoryDB, page_id: &str) -> i64 {
        if db
            .get_app_metadata(&attempt_key(page_id))
            .await
            .unwrap()
            .is_some()
        {
            1
        } else {
            0
        }
    }

    /// Round-4 finding (LOW): every terminal citation write (annotate
    /// success, attempts-exhausted `[]`, give-up `[]`) used to leave the
    /// attempt-key row behind forever -- success and the poison-pill wrote
    /// `"0"` instead of deleting, and the give-up paths never touched the
    /// key at all even when an earlier failed attempt on the same
    /// generation had left one. Round 5 replaced the per-generation-key
    /// scheme with a single per-page key whose VALUE encodes the
    /// generation, cleaned up via
    /// `delete_app_metadata_if_value_starts_with` gated on the terminal
    /// write's own CAS having landed.
    #[tokio::test]
    async fn backfill_terminal_writes_delete_the_attempt_counter() {
        let (db, _dir) = crate::db::tests::test_db().await;
        let prompts = PromptRegistry::default();

        // An unrelated page's key must survive every cleanup below.
        db.set_app_metadata(&attempt_key("unrelated_page"), "v1:s1:2")
            .await
            .unwrap();

        // -- Success case -- built manually (not `seed_backfill_page`,
        // which hardcodes evidence memory id "mem_a" and would collide with
        // the poison-pill page's own seeding below).
        let now = chrono::Utc::now().to_rfc3339();
        db.insert_page(
            "p_cleanup_success",
            "T",
            None,
            BACKFILL_BODY,
            None,
            None,
            &[],
            &now,
        )
        .await
        .unwrap();
        insert_test_memory(&db, "mem_cleanup_success", BACKFILL_MEM_CONTENT).await;
        db.link_page_evidence(
            "p_cleanup_success",
            "memory",
            Some("mem_cleanup_success"),
            None,
            "test",
        )
        .await
        .unwrap();
        let version = db
            .get_page("p_cleanup_success")
            .await
            .unwrap()
            .unwrap()
            .version;
        let source_revision = db
            .get_page_source_revision("p_cleanup_success")
            .await
            .unwrap();
        // A stray row from an earlier failed attempt on this exact
        // generation, proving the delete removes something real rather
        // than deleting nothing.
        db.set_app_metadata(
            &attempt_key("p_cleanup_success"),
            &format!(
                "{}1",
                attempt_generation(
                    &incarnation_of(&db, "p_cleanup_success").await,
                    version,
                    source_revision
                )
            ),
        )
        .await
        .unwrap();

        let annotated = format!("{BACKFILL_BODY}[1]");
        let llm: Arc<dyn LlmProvider> = Arc::new(MockProvider::new(&annotated));
        run_citation_backfill_slice(&db, &llm, &prompts)
            .await
            .unwrap();
        let page = db.get_page("p_cleanup_success").await.unwrap().unwrap();
        assert_eq!(
            page.citations.len(),
            1,
            "sanity: p_cleanup_success must have actually succeeded"
        );
        assert_eq!(
            count_attempt_rows(&db, "p_cleanup_success").await,
            0,
            "the annotate-success terminal write must delete every attempt row for this page"
        );

        // -- Poison-pill case --
        db.insert_page(
            "p_cleanup_poison",
            "T",
            None,
            BACKFILL_BODY,
            None,
            None,
            &[],
            &now,
        )
        .await
        .unwrap();
        insert_test_memory(&db, "mem_cleanup_poison", BACKFILL_MEM_CONTENT).await;
        db.link_page_evidence(
            "p_cleanup_poison",
            "memory",
            Some("mem_cleanup_poison"),
            None,
            "test",
        )
        .await
        .unwrap();
        let rewritten = "A completely different sentence about something else.[1]";
        let llm_poison: Arc<dyn LlmProvider> = Arc::new(MockProvider::new(rewritten));
        for _ in 0..3 {
            run_citation_backfill_slice(&db, &llm_poison, &prompts)
                .await
                .unwrap();
        }
        assert!(
            !db.get_pages_missing_citations(10)
                .await
                .unwrap()
                .contains(&"p_cleanup_poison".to_string()),
            "sanity: p_cleanup_poison must have actually poison-pilled"
        );
        assert_eq!(
            count_attempt_rows(&db, "p_cleanup_poison").await,
            0,
            "the attempts-exhausted terminal write must delete every attempt row for this page"
        );

        assert_eq!(
            db.get_app_metadata(&attempt_key("unrelated_page"))
                .await
                .unwrap()
                .as_deref(),
            Some("v1:s1:2"),
            "an unrelated page's key must survive both cleanups above"
        );
    }

    /// Round-5 finding F2/F3 (LOW): the poison-pill's terminal write
    /// (`set_page_citations_with_changelog_at_version`) is itself CAS-gated
    /// on `(version, source_revision)`. If that CAS is rejected -- the page
    /// moved on since the caller's own stale read -- the attempt counter
    /// must be left exactly as it was: a rejected write is not a terminal
    /// write for the generation that rejected it, and deleting the row
    /// anyway would either lose real attempt history or (worse) wipe a
    /// counter a fresh generation had already started writing to.
    #[tokio::test]
    async fn record_annotate_failure_leaves_the_counter_when_the_poison_cas_is_rejected() {
        let (db, _dir) = crate::db::tests::test_db().await;
        let now = chrono::Utc::now().to_rfc3339();
        db.insert_page(
            "p_poison_cas_rejected",
            "T",
            None,
            BACKFILL_BODY,
            None,
            None,
            &[],
            &now,
        )
        .await
        .unwrap();
        let page = db.get_page("p_poison_cas_rejected").await.unwrap().unwrap();
        let version = page.version;
        let stale_source_revision = db
            .get_page_source_revision("p_poison_cas_rejected")
            .await
            .unwrap();

        // Seed 2 prior failures against the (version, stale_source_revision)
        // generation -- the call below is the 3rd, reaching the poison
        // threshold and attempting the terminal CAS write.
        let key = attempt_key("p_poison_cas_rejected");
        let incarnation = incarnation_of(&db, "p_poison_cas_rejected").await;
        let generation = attempt_generation(&incarnation, version, stale_source_revision);
        db.set_app_metadata(&key, &format!("{generation}2"))
            .await
            .unwrap();

        // Advance the ACTUAL page past `stale_source_revision` -- the CAS
        // inside the poison branch below will target the now-superseded
        // value and must be rejected.
        insert_test_memory(&db, "mem_poison_cas_rejected", BACKFILL_MEM_CONTENT).await;
        db.link_page_source("p_poison_cas_rejected", "mem_poison_cas_rejected", "test")
            .await
            .unwrap();
        let current_source_revision = db
            .get_page_source_revision("p_poison_cas_rejected")
            .await
            .unwrap();
        assert_ne!(
            current_source_revision, stale_source_revision,
            "sanity: the attach must advance source_revision past the stale value"
        );

        record_annotate_failure(
            &db,
            "p_poison_cas_rejected",
            &incarnation,
            version,
            stale_source_revision,
            "citation backfill gave up: test",
        )
        .await
        .unwrap();

        assert!(
            db.get_pages_missing_citations(10)
                .await
                .unwrap()
                .contains(&"p_poison_cas_rejected".to_string()),
            "citations must still be NULL -- a rejected CAS must not have poison-pilled the page"
        );
        assert_eq!(
            db.get_app_metadata(&key).await.unwrap().as_deref(),
            Some(format!("{generation}2").as_str()),
            "a rejected terminal CAS must leave the counter exactly as seeded, not delete it"
        );
    }

    /// Round-5 finding F2/F3: the two "give up without evidence" branches
    /// discard the attempt counter unconditionally on the old scheme, so a
    /// stray row left by an earlier failed attempt on this exact generation
    /// must still be cleaned up by a give-up whose own terminal CAS lands
    /// (this give-up never itself wrote the row, but is still responsible
    /// for the generation's cleanup once the row's generation matches its
    /// own terminal write).
    #[tokio::test]
    async fn give_up_branches_delete_the_counter_only_when_their_write_lands() {
        let (db, _dir) = crate::db::tests::test_db().await;
        seed_backfill_page(&db, "p_giveup_cleanup", false).await;
        let page = db.get_page("p_giveup_cleanup").await.unwrap().unwrap();
        let source_revision = db
            .get_page_source_revision("p_giveup_cleanup")
            .await
            .unwrap();
        db.set_app_metadata(
            &attempt_key("p_giveup_cleanup"),
            &format!(
                "{}1",
                attempt_generation(
                    &incarnation_of(&db, "p_giveup_cleanup").await,
                    page.version,
                    source_revision
                )
            ),
        )
        .await
        .unwrap();

        let llm: Arc<dyn LlmProvider> = Arc::new(MockProvider::unavailable());
        run_citation_backfill_slice(&db, &llm, &PromptRegistry::default())
            .await
            .unwrap();

        assert!(
            !db.get_pages_missing_citations(10)
                .await
                .unwrap()
                .contains(&"p_giveup_cleanup".to_string()),
            "sanity: the give-up (no source evidence) must have poison-pilled to '[]'"
        );
        assert_eq!(
            count_attempt_rows(&db, "p_giveup_cleanup").await,
            0,
            "the give-up's own landed terminal write must delete the pre-existing attempt row \
             even though this give-up never itself wrote it"
        );
    }

    /// Round-5 finding F2/F3: under the single-row-per-page scheme, a
    /// generation rollover must overwrite the row in place rather than
    /// leaving the old generation's row behind under a different key --
    /// there is only ever ONE `app_metadata` row for a page's attempt
    /// counter, for its whole lifetime.
    #[tokio::test]
    async fn generation_rollover_keeps_exactly_one_attempt_row() {
        let (db, _dir) = crate::db::tests::test_db().await;
        seed_backfill_page(&db, "p_rollover", true).await;

        let rewritten = "A completely different sentence about something else.[1]";
        let llm: Arc<dyn LlmProvider> = Arc::new(MockProvider::new(rewritten));
        let prompts = PromptRegistry::default();
        run_citation_backfill_tick(&db, &llm, &prompts)
            .await
            .unwrap();

        let version = db.get_page("p_rollover").await.unwrap().unwrap().version;

        insert_test_memory(&db, "mem_rollover_new", "A newly attached source").await;
        db.link_page_source("p_rollover", "mem_rollover_new", "test")
            .await
            .unwrap();
        let new_source_revision = db.get_page_source_revision("p_rollover").await.unwrap();

        run_citation_backfill_tick(&db, &llm, &prompts)
            .await
            .unwrap();

        assert_eq!(
            count_attempt_rows(&db, "p_rollover").await,
            1,
            "exactly one attempt row must ever exist for a page"
        );
        assert_eq!(
            db.get_app_metadata(&attempt_key("p_rollover"))
                .await
                .unwrap()
                .as_deref(),
            Some(
                format!(
                    "{}1",
                    attempt_generation(
                        &incarnation_of(&db, "p_rollover").await,
                        version,
                        new_source_revision
                    )
                )
                .as_str()
            ),
            "the rolled-over generation's count must start fresh at 1, overwriting the old \
             generation's value in place"
        );
    }

    /// Delete-and-recreate ABA at the counter: a re-created page restarts at
    /// the same `version`/`source_revision` the old row started at, so the
    /// generation prefix must carry the incarnation too, or failures
    /// recorded against the OLD row would count toward poison-pilling the
    /// NEW one. A pre-127 value (no incarnation) is a foreign generation for
    /// the same reason.
    #[test]
    fn attempts_recorded_against_a_previous_incarnation_count_as_zero() {
        let old = attempt_generation("0123", 1, 0);
        let new = attempt_generation("89ab", 1, 0);
        assert_ne!(old, new);
        assert_eq!(parse_attempts(&format!("{old}2"), &new), 0);
        assert_eq!(parse_attempts(&format!("{new}2"), &new), 2);
        assert_eq!(parse_attempts("v1:s0:2", &new), 0);
    }

    /// Round-5 finding F2/F3, citations-level: the same guarantee
    /// `delete_app_metadata_if_value_starts_with_only_deletes_a_matching_value`
    /// proves at the db level (db/main_tests.rs), exercised through the
    /// citation-backfill key/generation helpers this feature actually uses.
    #[tokio::test]
    async fn terminal_cleanup_does_not_touch_a_newer_generation() {
        let (db, _dir) = crate::db::tests::test_db().await;
        let key = attempt_key("p_generation_race");
        let older = attempt_generation("same", 1, 1);
        let newer = attempt_generation("same", 1, 2);
        db.set_app_metadata(&key, &format!("{newer}1"))
            .await
            .unwrap();

        let deleted_stale = db
            .delete_app_metadata_if_value_starts_with(&key, &older)
            .await
            .unwrap();
        assert!(
            !deleted_stale,
            "an older generation's prefix must not delete a row a newer generation already wrote"
        );
        assert_eq!(
            db.get_app_metadata(&key).await.unwrap().as_deref(),
            Some(format!("{newer}1").as_str()),
            "the newer generation's row must be untouched"
        );

        let deleted_matching = db
            .delete_app_metadata_if_value_starts_with(&key, &newer)
            .await
            .unwrap();
        assert!(
            deleted_matching,
            "the matching generation's prefix must delete the row"
        );
        assert_eq!(db.get_app_metadata(&key).await.unwrap(), None);
    }

    #[tokio::test]
    async fn backfill_provider_error_at_attempt_cap_is_recorded_and_terminal() {
        let (db, _dir) = crate::db::tests::test_db().await;
        seed_backfill_page(&db, "p_provider_error", true).await;
        let version = db
            .get_page("p_provider_error")
            .await
            .unwrap()
            .unwrap()
            .version;
        let source_revision = db
            .get_page_source_revision("p_provider_error")
            .await
            .unwrap();
        let key = attempt_key("p_provider_error");
        db.set_app_metadata(
            &key,
            &format!(
                "{}2",
                attempt_generation(
                    &incarnation_of(&db, "p_provider_error").await,
                    version,
                    source_revision
                )
            ),
        )
        .await
        .unwrap();

        let llm: Arc<dyn LlmProvider> = Arc::new(MockProvider::unavailable());
        let selected = run_citation_backfill_slice(&db, &llm, &PromptRegistry::default())
            .await
            .expect("a provider failure must advance durable retry state");

        assert_eq!(selected, 1);
        assert!(
            !db.get_pages_missing_citations(10)
                .await
                .unwrap()
                .contains(&"p_provider_error".to_string()),
            "the third provider failure must terminally drain this Page generation"
        );
        assert_eq!(
            db.get_app_metadata(&key).await.unwrap(),
            None,
            "the terminal attempt must delete the generation-scoped counter, not reset it to \
             \"0\""
        );
        let log = db.get_page_changelog("p_provider_error").await.unwrap();
        assert!(
            log.contains("provider error after 3 attempts"),
            "changelog: {log}"
        );
    }

    #[tokio::test]
    async fn backfill_happy_path_preserves_source_memory_ids() {
        // Regression: the annotate-success path must not clobber
        // `source_memory_ids` with an empty array (it broke
        // page refresh / `max_source_trust_tier` / page-growth append, which
        // all read the page's linked sources back).
        let (db, _dir) = crate::db::tests::test_db().await;
        let now = chrono::Utc::now().to_rfc3339();
        db.insert_page(
            "p_sources",
            "T",
            None,
            BACKFILL_BODY,
            None,
            None,
            &["mem_a"],
            &now,
        )
        .await
        .unwrap();
        insert_test_memory(&db, "mem_a", BACKFILL_MEM_CONTENT).await;
        db.link_page_evidence("p_sources", "memory", Some("mem_a"), None, "test")
            .await
            .unwrap();

        let annotated = format!("{BACKFILL_BODY}[1]");
        let llm: Arc<dyn LlmProvider> = Arc::new(MockProvider::new(&annotated));
        let prompts = PromptRegistry::default();

        run_citation_backfill_tick(&db, &llm, &prompts)
            .await
            .unwrap();

        let page = db.get_page("p_sources").await.unwrap().unwrap();
        assert_eq!(
            page.source_memory_ids,
            vec!["mem_a".to_string()],
            "source_memory_ids must survive the annotate-only save"
        );
    }

    #[tokio::test]
    async fn backfill_zero_markers_retries_before_poison_pill() {
        // Regression: a guard-passing output with zero [N] markers must count
        // toward the 3-attempt poison-pill (spec §6: "guard rejections OR
        // zero markers"), not drain the page on the first tick.
        let (db, _dir) = crate::db::tests::test_db().await;
        seed_backfill_page(&db, "p_zero", true).await;

        // Guard-passing (unchanged prose), but no [N] markers inserted.
        let llm: Arc<dyn LlmProvider> = Arc::new(MockProvider::new(BACKFILL_BODY));
        let prompts = PromptRegistry::default();

        run_citation_backfill_tick(&db, &llm, &prompts)
            .await
            .unwrap();

        assert!(
            db.get_pages_missing_citations(10)
                .await
                .unwrap()
                .contains(&"p_zero".to_string()),
            "citations should still be NULL after one zero-marker attempt (retry, not drain)"
        );
        let version = db.get_page("p_zero").await.unwrap().unwrap().version;
        let source_revision = db.get_page_source_revision("p_zero").await.unwrap();
        let attempts = db.get_app_metadata(&attempt_key("p_zero")).await.unwrap();
        assert_eq!(
            attempts.as_deref(),
            Some(
                format!(
                    "{}1",
                    attempt_generation(
                        &incarnation_of(&db, "p_zero").await,
                        version,
                        source_revision
                    )
                )
                .as_str()
            )
        );

        // Two more zero-marker ticks trigger the poison-pill.
        for _ in 0..2 {
            run_citation_backfill_tick(&db, &llm, &prompts)
                .await
                .unwrap();
        }
        assert!(
            !db.get_pages_missing_citations(10)
                .await
                .unwrap()
                .contains(&"p_zero".to_string()),
            "citations should be '[]' after 3 zero-marker attempts (gave up)"
        );
        let log = db.get_page_changelog("p_zero").await.unwrap();
        assert!(
            log.contains("citation backfill gave up"),
            "changelog: {log}"
        );
    }

    /// Round-3 finding (LOW): the attempt budget is matched on BOTH
    /// `version` and `source_revision`, not `version` alone -- round 5 moved
    /// that match from the `app_metadata` KEY to a generation prefix in the
    /// VALUE (`attempt_generation`/`parse_attempts`), but the guarantee is
    /// the same. A source attach (`link_page_source`) bumps only
    /// `source_revision`, so two failed attempts against the OLD evidence
    /// set followed by an attach followed by one failure on the NEW
    /// evidence must count as attempt 1 of a fresh budget, not attempt 3 of
    /// the old one -- the new evidence has never actually been tried 3
    /// times, so poison-pilling it now would throw away citations the model
    /// was never even given a fair shot at.
    #[tokio::test]
    async fn attempt_budget_resets_when_source_revision_advances_mid_generation() {
        let (db, _dir) = crate::db::tests::test_db().await;
        seed_backfill_page(&db, "p_budget_reset", true).await;

        let rewritten = "A completely different sentence about something else.[1]";
        let llm: Arc<dyn LlmProvider> = Arc::new(MockProvider::new(rewritten));
        let prompts = PromptRegistry::default();

        // Two guard rejections against the ORIGINAL source_revision
        // generation.
        for _ in 0..2 {
            run_citation_backfill_tick(&db, &llm, &prompts)
                .await
                .unwrap();
        }
        let version = db
            .get_page("p_budget_reset")
            .await
            .unwrap()
            .unwrap()
            .version;
        let original_source_revision = db.get_page_source_revision("p_budget_reset").await.unwrap();
        assert_eq!(
            db.get_app_metadata(&attempt_key("p_budget_reset"))
                .await
                .unwrap()
                .as_deref(),
            Some(
                format!(
                    "{}2",
                    attempt_generation(
                        &incarnation_of(&db, "p_budget_reset").await,
                        version,
                        original_source_revision
                    )
                )
                .as_str()
            ),
            "sanity: two consecutive rejections must have recorded 2 attempts \
             against the original generation"
        );

        // A concurrent source attach advances the generation: bumps
        // `source_revision` (and resets `citations`, already NULL) without
        // touching `version`.
        insert_test_memory(
            &db,
            "mem_budget_new",
            "A newly attached source mid-generation",
        )
        .await;
        db.link_page_source("p_budget_reset", "mem_budget_new", "test")
            .await
            .unwrap();
        let new_source_revision = db.get_page_source_revision("p_budget_reset").await.unwrap();
        assert_ne!(
            new_source_revision, original_source_revision,
            "sanity: the attach must advance source_revision"
        );

        // One more rejection, now against the NEW generation.
        run_citation_backfill_tick(&db, &llm, &prompts)
            .await
            .unwrap();

        assert!(
            db.get_pages_missing_citations(10)
                .await
                .unwrap()
                .contains(&"p_budget_reset".to_string()),
            "one failure on a fresh generation must not poison-pill it -- the \
             old generation's 2 failures must not carry over just because \
             `version` is unchanged"
        );
        let attempts_after = db
            .get_app_metadata(&attempt_key("p_budget_reset"))
            .await
            .unwrap();
        assert_eq!(
            attempts_after.as_deref(),
            Some(
                format!(
                    "{}1",
                    attempt_generation(
                        &incarnation_of(&db, "p_budget_reset").await,
                        version,
                        new_source_revision
                    )
                )
                .as_str()
            ),
            "the new generation's attempt count must start fresh at 1, overwriting the old \
             generation's value in place -- exactly one app_metadata row for this page, ever"
        );
    }

    #[tokio::test]
    async fn backfill_no_evidence_page_gives_up_without_llm_call() {
        let (db, _dir) = crate::db::tests::test_db().await;
        seed_backfill_page(&db, "p_noevidence", false).await;

        // An unavailable provider errors on every call; if the tick tried to
        // call it, the whole tick would return Err and this test would fail.
        let llm: Arc<dyn LlmProvider> = Arc::new(MockProvider::unavailable());
        let prompts = PromptRegistry::default();

        run_citation_backfill_tick(&db, &llm, &prompts)
            .await
            .unwrap();

        let page = db.get_page("p_noevidence").await.unwrap().unwrap();
        assert!(page.citations.is_empty());
        assert!(
            !db.get_pages_missing_citations(10)
                .await
                .unwrap()
                .contains(&"p_noevidence".to_string()),
            "citations should be '[]' (gave up), not NULL"
        );
        let log = db.get_page_changelog("p_noevidence").await.unwrap();
        assert!(
            log.contains("citation backfill gave up"),
            "changelog: {log}"
        );
    }

    /// Guard B: evidence LOCATORS are non-empty (unlike
    /// `backfill_no_evidence_page_gives_up_without_llm_call`, which has no
    /// evidence at all), but every locator fails to resolve to a content row
    /// -- a provenance data bug (e.g. a genuinely pruned chunk), not an
    /// annotate failure. `MockProvider::unavailable()` errors on any call,
    /// so if the guard failed to fire, the slice would either fall through
    /// to `record_annotate_failure` (setting the attempt key) or return Err.
    ///
    /// The give-up must still leave the missing-citations selection
    /// (`citations = '[]'`, exactly like the "no source evidence" and
    /// "3 failed attempts" give-ups right above/below): leaving `citations`
    /// NULL would re-select this exact page on every later slice forever
    /// (its place in the queue never moves -- nothing here ever touches
    /// `last_modified`), starving every page queued behind it. The second
    /// half of this test is the starvation regression: a second, resolvable
    /// page queued behind p_orphan must get its turn on the very next
    /// slice.
    #[tokio::test]
    async fn backfill_empty_numbered_skips_without_attempt_or_llm_call() {
        let (db, _dir) = crate::db::tests::test_db().await;
        let now = chrono::Utc::now().to_rfc3339();
        db.insert_page("p_orphan", "T", None, BACKFILL_BODY, None, None, &[], &now)
            .await
            .unwrap();
        // Evidence points at a locator with no matching `memories` row at
        // all -- not inserted here on purpose.
        db.link_page_evidence("p_orphan", "memory", Some("orphan_locator"), None, "test")
            .await
            .unwrap();

        let llm: Arc<dyn LlmProvider> = Arc::new(MockProvider::unavailable());
        let prompts = PromptRegistry::default();

        let selected = run_citation_backfill_slice(&db, &llm, &prompts)
            .await
            .expect("the guard must fire before ever calling the (unavailable) LLM");
        assert_eq!(selected, 1, "the slice must select p_orphan");

        assert!(
            !db.get_pages_missing_citations(10)
                .await
                .unwrap()
                .contains(&"p_orphan".to_string()),
            "citations must become '[]' (not stay NULL) so the page leaves \
             the missing-citations selection; NULL would re-select the same \
             page forever and starve every page behind it"
        );
        let attempts = db.get_app_metadata(&attempt_key("p_orphan")).await.unwrap();
        assert_eq!(
            attempts, None,
            "a provenance data bug must not spend an attempt -- an attempt \
             key here would mean the LLM was actually called \
             (MockProvider::unavailable would error and record one)"
        );
        let log = db.get_page_changelog("p_orphan").await.unwrap();
        assert!(
            log.contains("citation backfill gave up: 1 evidence locator(s) resolve to no content"),
            "changelog: {log}"
        );

        // Starvation regression: a second, resolvable page queued behind
        // p_orphan must get annotated on the very next slice, proving the
        // give-up actually freed the queue instead of re-selecting p_orphan
        // forever.
        seed_backfill_page(&db, "p_resolvable", true).await;
        let annotated = format!("{BACKFILL_BODY}[1]");
        let llm2: Arc<dyn LlmProvider> = Arc::new(MockProvider::new(&annotated));
        let selected2 = run_citation_backfill_slice(&db, &llm2, &prompts)
            .await
            .unwrap();
        assert_eq!(selected2, 1, "the second slice must select p_resolvable");
        let resolved = db.get_page("p_resolvable").await.unwrap().unwrap();
        assert_eq!(
            resolved.citations.len(),
            1,
            "p_resolvable must get annotated on the very next slice, not \
             starved behind p_orphan: {:?}",
            resolved.citations
        );
    }

    /// Round-4 finding (LOW): `get_page_source_revision` errors with
    /// `Validation("page '...' does not exist")` on a missing row. The
    /// backfill loop's first per-page read used to be that call, so a page
    /// deleted between selection (`get_pages_missing_citations`, which
    /// materializes the whole batch up front) and its own turn in the loop
    /// aborted the ENTIRE slice with `Err`, discarding whatever pages ahead
    /// of it in the batch had already been annotated. Fixed by
    /// `try_get_page_source_revision` (`Ok(None)` on a missing row) plus a
    /// `continue`, mirroring the existing `get_page` miss right below it.
    ///
    /// There is no live interposable await between `get_pages_missing_citations`
    /// and the first page's read (same reasoning as the read-order tests
    /// above), so this races the SECOND selected page's read against the
    /// FIRST page's blocking LLM call instead: two pages selected in one
    /// batch, the second deleted while the first is still mid-flight (proof
    /// the batch really did contain both before either was fully
    /// processed), first finishes and gets annotated normally, the loop
    /// then reaches the now-missing second page.
    #[tokio::test]
    async fn backfill_slice_skips_a_page_deleted_after_selection_instead_of_erroring() {
        let (db, _dir) = crate::db::tests::test_db().await;
        // Explicit timestamps: `get_pages_missing_citations` orders
        // `last_modified DESC`, so p_first is selected/processed before
        // p_deleted_mid_slice.
        let later = chrono::Utc::now().to_rfc3339();
        db.insert_page("p_first", "T", None, BACKFILL_BODY, None, None, &[], &later)
            .await
            .unwrap();
        insert_test_memory(&db, "mem_first", BACKFILL_MEM_CONTENT).await;
        db.link_page_evidence("p_first", "memory", Some("mem_first"), None, "test")
            .await
            .unwrap();

        db.insert_page(
            "p_deleted_mid_slice",
            "T",
            None,
            BACKFILL_BODY,
            None,
            None,
            &[],
            "2020-01-01T00:00:00Z",
        )
        .await
        .unwrap();
        insert_test_memory(&db, "mem_deleted", BACKFILL_MEM_CONTENT).await;
        db.link_page_evidence(
            "p_deleted_mid_slice",
            "memory",
            Some("mem_deleted"),
            None,
            "test",
        )
        .await
        .unwrap();

        let entered = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let llm: Arc<dyn LlmProvider> = Arc::new(BlockingCitationProvider {
            entered: entered.clone(),
            release: release.clone(),
            response: format!("{BACKFILL_BODY}[1]"),
        });
        let db = Arc::new(db);
        let task = {
            let db = db.clone();
            let llm = llm.clone();
            tokio::spawn(async move {
                run_citation_backfill_with_page_limit(
                    &db,
                    &llm,
                    &PromptRegistry::default(),
                    2,
                    None,
                )
                .await
            })
        };

        // p_first has entered its (blocked) LLM call -- both pages were
        // already selected into the batch by this point.
        entered.notified().await;
        db.delete_page("p_deleted_mid_slice").await.unwrap();
        release.notify_one();

        let selected = task
            .await
            .unwrap()
            .expect("a page deleted mid-slice must be skipped, not error the whole slice");
        assert_eq!(
            selected, 2,
            "the slice must still report both pages as selected"
        );

        let page = db.get_page("p_first").await.unwrap().unwrap();
        assert_eq!(
            page.citations.len(),
            1,
            "p_first, selected ahead of the deleted page, must still be annotated: {:?}",
            page.citations
        );
    }

    /// Round-2 doc-citation-locator fix: the give-up write's terminal CAS
    /// (`set_page_citations_with_changelog_at_version`) now also fences on
    /// `source_revision`, closing the window where a concurrent source
    /// attach (`link_page_source`) re-arms a page (citations back to NULL,
    /// source_revision bumped, `version` untouched) and a stale give-up
    /// write computed from evidence read before that attach would otherwise
    /// still match on `version` and clobber the re-armed page.
    ///
    /// The give-up paths never call the LLM, so unlike the annotate-success
    /// path (`citation_result_for_old_page_version_is_dropped`'s
    /// `BlockingCitationProvider` seam) there is no deterministic,
    /// test-interposable await between a give-up's evidence read and its
    /// terminal write to race a concurrent attach against directly -- see
    /// the round-2 report for that gap. This proves the fix's actual
    /// guarantee end-to-end instead: a page the sweep gave up on is re-armed
    /// by `link_page_source`, and the very next slice picks it up and
    /// annotates it, i.e. the new source_revision fence does not starve the
    /// page it exists to protect.
    #[tokio::test]
    async fn backfill_page_rearmed_by_link_page_source_after_giveup_is_annotated_next_slice() {
        let (db, _dir) = crate::db::tests::test_db().await;
        let now = chrono::Utc::now().to_rfc3339();
        db.insert_page("p_rearmed", "T", None, BACKFILL_BODY, None, None, &[], &now)
            .await
            .unwrap();
        // Evidence points at a locator with no matching `memories` row --
        // resolves to zero content, hitting the `numbered.is_empty()`
        // give-up (round-1's fix).
        db.link_page_evidence("p_rearmed", "memory", Some("orphan_locator"), None, "test")
            .await
            .unwrap();

        let llm: Arc<dyn LlmProvider> = Arc::new(MockProvider::unavailable());
        let prompts = PromptRegistry::default();
        let selected = run_citation_backfill_slice(&db, &llm, &prompts)
            .await
            .expect("the guard must skip before ever calling the (unavailable) LLM");
        assert_eq!(selected, 1, "the slice must select p_rearmed");
        assert!(
            !db.get_pages_missing_citations(10)
                .await
                .unwrap()
                .contains(&"p_rearmed".to_string()),
            "sanity: the give-up write must leave citations = '[]', not NULL"
        );

        // Re-arm the SAME page via link_page_source: resets citations to
        // NULL and bumps source_revision without touching version -- the
        // exact concurrent-attach shape the fix guards against, replayed
        // here sequentially (after the give-up commits) as a recovery
        // proof rather than a live interleaving.
        insert_test_memory(&db, "mem_rearmed", BACKFILL_MEM_CONTENT).await;
        db.link_page_source("p_rearmed", "mem_rearmed", "test")
            .await
            .unwrap();
        assert!(
            db.get_pages_missing_citations(10)
                .await
                .unwrap()
                .contains(&"p_rearmed".to_string()),
            "sanity: link_page_source must re-arm the page (citations back to NULL)"
        );

        let annotated = format!("{BACKFILL_BODY}[1]");
        let llm2: Arc<dyn LlmProvider> = Arc::new(MockProvider::new(&annotated));
        let selected2 = run_citation_backfill_slice(&db, &llm2, &prompts)
            .await
            .unwrap();
        assert_eq!(selected2, 1, "the next slice must select p_rearmed again");
        let page = db.get_page("p_rearmed").await.unwrap().unwrap();
        assert_eq!(
            page.citations.len(),
            1,
            "the source_revision fence must not starve the page it protects -- \
             p_rearmed must be annotated on the very next slice: {:?}",
            page.citations
        );
    }

    /// Change A end-to-end through the real backfill sweep: a document
    /// source page's evidence locator is a chunk `id` (document_enrichment.
    /// rs:297), not a `source_id`. Before the read-side fix this locator
    /// resolved to zero content rows (LOCATOR MISMATCH), building an empty
    /// numbered block; after the fix it resolves and the page annotates
    /// normally.
    #[tokio::test]
    async fn backfill_id_shaped_locator_resolves_and_annotates() {
        let (db, _dir) = crate::db::tests::test_db().await;
        let now = chrono::Utc::now().to_rfc3339();
        db.insert_page(
            "p_doc_chunk",
            "T",
            None,
            BACKFILL_BODY,
            None,
            None,
            &[],
            &now,
        )
        .await
        .unwrap();
        // A document chunk row: `id` distinct from `source_id`, mirroring
        // the chunk id document_enrichment.rs:297 mints.
        {
            let now_ts = chrono::Utc::now().timestamp();
            let conn = db.test_primary_session().await;
            conn.execute(
                "INSERT INTO memories (id, source_id, title, content, chunk_index, chunk_type, memory_type, source_agent, created_at, last_modified, confirmed, stability, source) \
                 VALUES ('chunk_id_0', 'doc_source_id', 'chunk_id_0', ?1, 0, 'text', 'fact', 'folder', ?2, ?2, 1, 'confirmed', 'memory')",
                libsql::params![BACKFILL_MEM_CONTENT.to_string(), now_ts],
            )
            .await
            .unwrap();
        }
        // Evidence locator is the chunk's id, not doc_source_id -- the exact
        // shape a document source page's evidence stores.
        db.link_page_evidence(
            "p_doc_chunk",
            "external_file",
            Some("chunk_id_0"),
            None,
            "test",
        )
        .await
        .unwrap();

        let annotated = format!("{BACKFILL_BODY}[1]");
        let llm: Arc<dyn LlmProvider> = Arc::new(MockProvider::new(&annotated));
        let prompts = PromptRegistry::default();

        run_citation_backfill_tick(&db, &llm, &prompts)
            .await
            .unwrap();

        let page = db.get_page("p_doc_chunk").await.unwrap().unwrap();
        assert_eq!(
            page.citations.len(),
            1,
            "the id-shaped locator must resolve to content, producing a \
             non-empty numbered block and a real citation: {:?}",
            page.citations
        );
        assert_eq!(page.citations[0].locator, "chunk_id_0");
        assert!(
            !db.get_pages_missing_citations(10)
                .await
                .unwrap()
                .contains(&"p_doc_chunk".to_string()),
            "page should no longer be citations-missing"
        );
    }

    /// Relocated from `tests/page_citations_e2e.rs` (G6 Stage 2 PR 2b):
    /// `link_page_evidence` closed to `#[cfg(test)]` (Q2 ruling), and
    /// `#[cfg(test)]` is invisible across the `tests/` integration-binary
    /// boundary, so this helper's manual evidence attach no longer compiled
    /// there. Moved into the crate's own unit-test suite, where it does.
    /// Exercises the real `create_page` API (not the lower-level
    /// `insert_page`), unlike this module's other `seed_backfill_page`.
    async fn seed_backfill_page_via_create_page(
        db: &crate::db::MemoryDB,
        body: &str,
        mem_id: &str,
        mem_content: &str,
    ) -> String {
        insert_test_memory(db, mem_id, mem_content).await;
        let result = crate::post_write::create_page(
            db,
            wenlan_types::requests::CreateConceptRequest {
                title: "T".to_string(),
                content: body.to_string(),
                summary: None,
                entity_id: None,
                space: None.into(),
                source_memory_ids: vec![],
                creation_kind: Some("authored".to_string()),
                workspace: None,
            },
            "test",
            None,
        )
        .await
        .unwrap();
        db.link_page_evidence(&result.id, "memory", Some(mem_id), None, "test")
            .await
            .unwrap();
        result.id
    }

    /// Relocated from `tests/page_citations_e2e.rs::backfill_annotates_legacy_page`.
    /// Assertions unchanged.
    #[tokio::test]
    async fn backfill_annotates_legacy_page_via_create_page() {
        let (db, _dir) = crate::db::tests::test_db().await;
        let page_id =
            seed_backfill_page_via_create_page(&db, BACKFILL_BODY, "mem_a", BACKFILL_MEM_CONTENT)
                .await;
        assert!(db
            .get_pages_missing_citations(10)
            .await
            .unwrap()
            .contains(&page_id));

        let annotated = format!("{BACKFILL_BODY}[1]");
        let llm: Arc<dyn LlmProvider> = Arc::new(MockProvider::new(&annotated));
        let prompts = PromptRegistry::default();

        run_citation_backfill_tick(&db, &llm, &prompts)
            .await
            .unwrap();

        let page = db.get_page(&page_id).await.unwrap().unwrap();
        assert_eq!(
            page.content, annotated,
            "prose stays byte-identical modulo the inserted marker"
        );
        assert_eq!(page.citations.len(), 1, "citations: {:?}", page.citations);
        assert!(page.citations[0].shares_words());
        assert!(
            !db.get_pages_missing_citations(10)
                .await
                .unwrap()
                .contains(&page_id),
            "page should no longer be citations-missing"
        );
        let changelog = db.get_page_changelog(&page_id).await.unwrap();
        assert!(
            changelog.contains("citation_backfill"),
            "changelog: {changelog}"
        );
    }

    /// Relocated from `tests/page_citations_e2e.rs::backfill_guard_rejects_rewrite_then_poison_pills`.
    /// Assertions unchanged.
    #[tokio::test]
    async fn backfill_guard_rejects_rewrite_then_poison_pills_via_create_page() {
        let (db, _dir) = crate::db::tests::test_db().await;
        let page_id =
            seed_backfill_page_via_create_page(&db, BACKFILL_BODY, "mem_a", BACKFILL_MEM_CONTENT)
                .await;

        let rewritten = "A completely different sentence about something else entirely.[1]";
        let llm: Arc<dyn LlmProvider> = Arc::new(MockProvider::new(rewritten));
        let prompts = PromptRegistry::default();

        // 3 consecutive rejected ticks poison-pill the page.
        for _ in 0..3 {
            run_citation_backfill_tick(&db, &llm, &prompts)
                .await
                .unwrap();
        }

        let page = db.get_page(&page_id).await.unwrap().unwrap();
        assert_eq!(page.content, BACKFILL_BODY, "prose must never be rewritten");
        assert!(page.citations.is_empty());
        assert!(
            !db.get_pages_missing_citations(10)
                .await
                .unwrap()
                .contains(&page_id),
            "citations should be '[]' (gave up), not NULL"
        );
        let changelog = db.get_page_changelog(&page_id).await.unwrap();
        assert!(
            changelog.contains("citation backfill gave up"),
            "changelog: {changelog}"
        );
    }

    fn numbered(texts: &[&str]) -> Vec<NumberedSource> {
        texts
            .iter()
            .enumerate()
            .map(|(i, text)| NumberedSource {
                index: u32::try_from(i + 1).unwrap(),
                source_kind: "memory".to_string(),
                locator: format!("mem_w{}", i + 1),
                text: (*text).to_string(),
            })
            .collect()
    }

    fn statuses(body: &str, sources: &[NumberedSource]) -> Vec<(u32, String, String)> {
        process_citation_output(body, sources)
            .1
            .into_iter()
            .map(|c| (c.marker, c.status, c.scope))
            .collect()
    }

    const LAUNCH: &str = "發布日期定在一月十二日星期二。";
    const PRICE: &str = "專業版每人每月十二美元。";
    const LONG_ASIDE: &str = "週末大家一起去爬山，天氣很好，山上很涼，回程還吃了很好吃的牛肉麵和甜點，晚上又看了一部很長的老電影。";

    /// Sources that say more than the page does, as saved notes do; a source
    /// no longer than its sentence would pass against any page holding it.
    fn long_sources() -> Vec<NumberedSource> {
        let rest = "其他議題包含客服排班、伺服器搬遷、會計報表、辦公室租約、新人訓練、印刷廠報價、攝影棚檔期、字型授權與倉庫盤點。";
        numbered(&[&format!("{LAUNCH}{rest}"), &format!("{PRICE}{rest}")])
    }

    #[test]
    fn a_chinese_sentence_is_checked_apart_from_what_stands_beside_it() {
        let sources = long_sources();
        let ok = |marker| (marker, "verified".to_string(), "sentence".to_string());
        let bare = LAUNCH.trim_end_matches('。');
        for body in [
            format!("{LAUNCH}[1]{LONG_ASIDE}"),
            format!("{LAUNCH} [1] {LONG_ASIDE}"),
            format!("{LONG_ASIDE}{LAUNCH}[1]"),
            format!("{LONG_ASIDE}\n{LAUNCH} [1]\n{LONG_ASIDE}"),
            format!("{bare}[1]。{LONG_ASIDE}"),
            format!("{bare}！[1]{LONG_ASIDE}"),
            format!("{bare}？[1]{LONG_ASIDE}"),
            // Closing quotes and Markdown belong to the sentence they close.
            format!("他說：「{LAUNCH}」[1]{LONG_ASIDE}"),
            format!("『{LAUNCH}』[1]{LONG_ASIDE}"),
            format!("《{LAUNCH}》[1]{LONG_ASIDE}"),
            format!("**{LAUNCH}**[1]{LONG_ASIDE}"),
            // A marker that opens a line cites that line.
            format!("{LONG_ASIDE}\n[1]{LAUNCH}{LONG_ASIDE}"),
            format!("{LONG_ASIDE}\n[1] {LAUNCH}{LONG_ASIDE}"),
            format!("{LONG_ASIDE}\n- [1] {LAUNCH}\n- {LONG_ASIDE}"),
            // English beside Chinese.
            format!("We went hiking together last weekend and enjoyed wonderful mountain weather. {LAUNCH}[1]Everybody watched another classic movie before heading home."),
        ] {
            assert_eq!(statuses(&body, &sources), [ok(1)], "{body}");
        }
        for body in [
            format!("{LAUNCH}[1]{PRICE}[2]{LONG_ASIDE}"),
            format!("**{LAUNCH}**[1]{PRICE}[2]{LONG_ASIDE}"),
            format!("[1] {LAUNCH}\n[2] {PRICE}"),
            format!("{LAUNCH}[1]\n[2] {PRICE}"),
            format!("1. [1] {LAUNCH}\n2. [2] {PRICE}"),
            // Only the last item ends in `。`.
            format!("1. [1] {bare}\n2. [2] {PRICE}"),
            format!("{LONG_ASIDE}\n重點：\n1. [1] {LAUNCH}\n2. [2] {PRICE}"),
        ] {
            assert_eq!(statuses(&body, &sources), [ok(1), ok(2)], "{body}");
        }
    }

    #[test]
    fn a_chinese_sentence_its_source_does_not_say_stays_unverified() {
        let body = format!("{LONG_ASIDE}[1]{PRICE}[2]");
        let got = statuses(&body, &long_sources());
        assert_eq!((got[0].0, got[0].1.as_str()), (1, "unverified"));
        assert_eq!((got[1].0, got[1].1.as_str()), (2, "verified"));
    }

    #[test]
    fn a_changed_source_only_doubts_the_chinese_sentence_that_cites_it() {
        let body = format!("{LAUNCH}[1]{PRICE}[2]");
        let mut citations = process_citation_output(&body, &long_sources()).1;
        assert_eq!(
            citation_claim_groups(&body, &citations),
            Some(vec![vec![1], vec![2]])
        );
        // Checked under the old boundary, it passed only together with [1].
        citations[1].score = 0.2;
        assert_eq!(citation_claim_groups(&body, &citations), None);

        // The same with two sources to a sentence.
        let body = format!("{LAUNCH}[1][2]{PRICE}[2]");
        let mut citations = process_citation_output(&body, &long_sources()).1;
        citations[0].status = "verified".into();
        citations[0].score = 0.3;
        assert_eq!(citation_claim_groups(&body, &citations), None);

        // English sentences were always judged apart, so nothing changes.
        let body = "The daemon binds to port 7878.[1] FastEmbed uses BGE-Base embeddings.[2]";
        let mut citations = process_citation_output(body, &srcs()).1;
        citations[0].score = 0.3;
        assert_eq!(
            citation_claim_groups(body, &citations),
            Some(vec![vec![1], vec![2]])
        );
    }

    #[test]
    fn write_citations_follow_the_number_the_writer_used() {
        let sources = numbered(&[
            "Lunch is served at noon in the cafeteria",
            BACKFILL_MEM_CONTENT,
        ]);
        let checked = check_numbered_citations(
            "The daemon binds to port 7878 by default [2].",
            &sources,
            &MemoryChunks::new(),
            false,
        )
        .unwrap();
        let Ok(WriteCitations::Checked {
            body,
            citations_json,
            summary,
            ..
        }) = checked
        else {
            panic!("a supported citation is checked, not refused");
        };
        assert!(body.contains("[2]"), "{body}");
        assert!(summary.starts_with("1 verified"), "{summary}");
        assert!(citations_json.contains("mem_w2"), "{citations_json}");
    }

    #[test]
    fn write_citations_refuse_claims_their_source_does_not_make() {
        // An invented claim, and a claim citing a source with no text left.
        let sources = numbered(&[BACKFILL_MEM_CONTENT, ""]);
        let content = "Quarterly revenue tripled after the marketing launch [1]. \
                       The cafeteria serves lunch at noon every weekday [2].";
        let Err(counts) =
            check_numbered_citations(content, &sources, &MemoryChunks::new(), false).unwrap()
        else {
            panic!("unsupported citations must be refused");
        };
        assert!(counts.starts_with("0 verified"), "{counts}");
    }

    #[tokio::test]
    async fn write_citations_read_sources_in_the_callers_order() {
        let (db, _dir) = crate::db::tests::test_db().await;
        insert_test_memory(
            &db,
            "mem_w_other",
            "Lunch is served at noon in the cafeteria",
        )
        .await;
        insert_test_memory(&db, "mem_w_port", BACKFILL_MEM_CONTENT).await;
        let ids = vec!["mem_w_other".to_string(), "mem_w_port".to_string()];
        let global = crate::read_scope::ReadScope::Global;
        let no_markers = check_write_citations(&db, BACKFILL_BODY, &ids, &global)
            .await
            .unwrap();
        assert!(matches!(no_markers, Ok(WriteCitations::Uncited { .. })));
        // Without sources a bracketed number is the writer's own text.
        let no_sources = check_write_citations(&db, "Step [1] comes first.", &[], &global)
            .await
            .unwrap();
        assert!(matches!(no_sources, Ok(WriteCitations::Uncited { .. })));
        let checked = check_write_citations(
            &db,
            "The daemon binds to port 7878 by default [2].",
            &ids,
            &global,
        )
        .await
        .unwrap();
        let Ok(WriteCitations::Checked { citations_json, .. }) = checked else {
            panic!("a supported citation is checked, not refused");
        };
        assert!(citations_json.contains("mem_w_port"), "{citations_json}");
        let refused = check_write_citations(
            &db,
            "The daemon binds to port 7878 by default [1].",
            &ids,
            &global,
        )
        .await
        .unwrap();
        assert!(
            refused.is_err(),
            "[1] is the lunch source, not the port one"
        );
        // A caller locked to another Space cannot learn what the memory says.
        let elsewhere = check_write_citations(
            &db,
            "The daemon binds to port 7878 by default [2].",
            &ids,
            &crate::read_scope::ReadScope::Space("elsewhere".into()),
        )
        .await;
        let Err(WenlanError::Validation(message)) = elsewhere else {
            panic!("a memory outside the Space reads as gone");
        };
        // Both sources are named by position only, never by content.
        assert!(
            message.starts_with("source_read_refused: positions=1,2 target=space;"),
            "{message}"
        );
        assert!(
            !message.contains("7878") && !message.contains("elsewhere"),
            "{message}"
        );
    }

    #[test]
    fn sources_are_listed_at_the_number_the_text_cites_them_by() {
        let source = |id: &str| wenlan_types::PageSourceWithMemory {
            source: wenlan_types::PageSource {
                page_id: "page".into(),
                memory_source_id: id.into(),
                linked_at: 0,
                link_reason: None,
            },
            memory: None,
            reference: None,
            replacement: None,
        };
        let order = |ids: &[&str], citations: &[PageCitation]| -> Vec<String> {
            let ids: Vec<String> = ids.iter().map(|id| id.to_string()).collect();
            sources_in_marker_order(["a", "b", "c", "d"].map(source).to_vec(), &ids, citations)
                .into_iter()
                .map(|s| s.source.memory_source_id)
                .collect()
        };
        // `[2]` is not cited, so an uncited source holds its place.
        let cited = [
            sentence_reference(1, 1, "c"),
            sentence_reference(2, 3, "a"),
            sentence_reference(3, 1, "c"),
            sentence_reference(4, 4, "gone"),
        ];
        assert_eq!(order(&[], &cited), ["c", "b", "a", "d"]);
        let ids = ["a", "b", "c", "d"].map(String::from);
        assert_eq!(
            source_ids_in_marker_order(&ids, &cited),
            ["c", "b", "a", "d"]
        );
        // Without citation records, the ids the page was written with decide.
        assert_eq!(order(&["d", "b"], &[]), ["d", "b", "a", "c"]);
    }

    #[test]
    fn the_pages_own_order_counts_only_while_its_numbers_are_kept() {
        let ids = ["b", "a", "c"].map(String::from);
        let citations = [
            sentence_reference(1, 1, "a"),
            sentence_reference(2, 2, "b"),
            sentence_reference(3, 3, "c"),
        ];
        let page = PageAsItStands {
            body: "Apples [1].\n\nBears [2].\n\nCats [3].",
            citations: &citations,
            source_ids: &ids,
            earlier: &[],
            other_spaces: None,
        };
        let read = |text: &str| order_the_text_kept(text, &ids, &page);
        assert_eq!(
            read("New.\n\nApples [1].\n\nMore cats [3].").unwrap(),
            ["a", "b", "c"]
        );
        // One word changed in a one-paragraph page.
        let line = PageAsItStands {
            body: "Apples fall [1]. Bears sleep [2].",
            ..page
        };
        assert!(order_the_text_kept("Apples drop [1]. Bears sleep [2].", &ids, &line).is_some());
        // Renumbered to match the list: `[3]` is the same either way.
        assert_eq!(read("Apples [2].\n\nBears [1].\n\nCats [3]."), None);
        assert!(order_the_text_kept("Apples [1].", &ids[..2], &page).is_none());
    }
}
