//! The frozen, minimized response contract for the query-only MCP profile.

use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use wenlan_types::{
    responses::SearchMemoryResponse, BriefReadResponse, BriefReadState, PageSourceWithMemory,
    SearchResult, SpaceRulesResponse,
};

/// What one reply may weigh, in estimated tokens. An estimate, not a count:
/// the client's tokenizer is not available here, so each non-ASCII character
/// (Chinese, Japanese, Korean and the like, often a token or more each) counts
/// as one token and ASCII counts about four characters to a token. A character
/// budget would let a Chinese reply carry several times the tokens of an
/// English one. An AI tool reads a tool result whole only up to a limit:
/// Claude Code warns at 10,000 tokens and saves a result over its default
/// MAX_MCP_OUTPUT_TOKENS of 25,000 to a file the model then has to grep. 8,000
/// stays under both. Measured problem: a `brief` over 100,000 characters and
/// `recall` replies of 70,000 to 160,000 on a copy of a real library, because
/// every work item and whole page bodies were sent.
pub(crate) const REPLY_BUDGET_TOKENS: usize = 8_000;

/// Estimated tokens of `text` (see [`REPLY_BUDGET_TOKENS`]).
pub(crate) fn estimate_tokens(text: &str) -> usize {
    let non_ascii = text.chars().filter(|c| !c.is_ascii()).count();
    let ascii = text.chars().count() - non_ascii;
    non_ascii + ascii.div_ceil(4)
}

/// Longest excerpt of a memory or page one hit shows. Chosen so a default
/// recall (10 memories plus the pages that come with them) is about half of
/// [`REPLY_BUDGET_TOKENS`]; `read_page` reads the whole page.
/// Work items by last change, newest first (stable for equal times). An item
/// from before `updated_at` existed falls back to when it was added.
pub(crate) fn newest_first<'a>(
    items: &'a [wenlan_types::BriefItem],
    except: Option<&str>,
) -> Vec<&'a wenlan_types::BriefItem> {
    let mut sorted: Vec<&wenlan_types::BriefItem> = items
        .iter()
        .filter(|item| except != Some(item.id.as_str()))
        .collect();
    sorted.sort_by_key(|item| std::cmp::Reverse(item.updated_at.max(item.added_at)));
    sorted
}

/// Pin the requested id or the single topic match selected by the daemon.
pub(crate) fn asked_item<'a>(
    brief: &'a wenlan_types::brief::Brief,
    id: Option<&str>,
) -> Option<&'a wenlan_types::BriefItem> {
    let mut items = brief.active.iter().chain(&brief.backlog);
    match id {
        Some(id) => items.find(|item| item.id == id),
        None => {
            let mut matches = items.filter(|item| item.details.is_some());
            let item = matches.next();
            if matches.next().is_none() {
                item
            } else {
                None
            }
        }
    }
}

/// Brief limits, shared with the full profile in tools.rs.
pub(crate) const BRIEF_SUMMARY_CHARS: usize = 2_000;
pub(crate) const BRIEF_ITEM_CHARS: usize = 300;

pub(crate) const EXCERPT_CHARS: usize = 600;

/// `text` cut to at most `max` characters on a character boundary, with a
/// trailing ellipsis when it was cut. The flag says whether it was cut.
pub(crate) fn clip_chars(text: &str, max: usize) -> (String, bool) {
    let text = text.trim();
    match text.char_indices().nth(max) {
        None => (text.to_string(), false),
        Some((end, _)) => (format!("{}…", text[..end].trim_end()), true),
    }
}

/// How many characters of `EXCERPT_CHARS` may come before the first found word.
const EXCERPT_LEAD_CHARS: usize = 120;

/// A found word counts only with this much room after it, so what the text
/// says about it is in the excerpt too.
const EXCERPT_TRAIL_CHARS: usize = 100;

/// Most query words an excerpt is placed by, rarest first.
const EXCERPT_WORDS: usize = 24;

/// A character of a script written without spaces between words.
fn is_wide(c: char) -> bool {
    c >= '\u{2E80}'
}

/// `c` in lower case, one character for one, so positions stay the same.
fn lower_char(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// The words of `query` an excerpt is placed by. Text written without spaces
/// (Chinese, Japanese) gives each pair of neighbouring characters. A two-letter
/// word counts only as a name ("AI", "Q3"), not as "of" or "to".
fn excerpt_words(query: &[char]) -> Vec<Vec<char>> {
    let wide = |c: &char| is_wide(*c);
    let mut words: Vec<Vec<char>> = Vec::new();
    for run in query.split(|c| !c.is_alphanumeric()) {
        for part in run.chunk_by(|a, b| wide(a) == wide(b)) {
            if wide(&part[0]) {
                words.extend(part.windows(2).map(<[char]>::to_vec));
            } else if part.len() > 2 || (part.len() == 2 && !part.iter().any(|c| c.is_lowercase()))
            {
                words.push(part.iter().copied().map(lower_char).collect());
            }
        }
    }
    words.sort();
    words.dedup();
    words
}

/// Where the excerpt of `chars` starts: the stretch that holds the most of the
/// query's words, rare words counting more. The opening when it holds as much,
/// or when no word is found.
fn best_excerpt_start(chars: &[char], query: &str) -> usize {
    let text: Vec<char> = chars.iter().copied().map(lower_char).collect();
    let query: Vec<char> = query.chars().take(400).collect();

    // Each word with the places it starts at, the rarest words first.
    let mut places: Vec<(usize, Vec<usize>)> = excerpt_words(&query)
        .into_iter()
        .map(|word| {
            let starts = (0..(text.len() + 1).saturating_sub(word.len()))
                .filter(|&at| {
                    text[at] == word[0]
                        && text[at..].starts_with(&word)
                        // A Latin word starts where a word starts.
                        && (is_wide(word[0])
                            || at == 0
                            || !text[at - 1].is_alphanumeric()
                            || is_wide(text[at - 1]))
                })
                .collect::<Vec<_>>();
            (word.len(), starts)
        })
        .filter(|(_, starts)| !starts.is_empty())
        .collect();
    places.sort_by_key(|(_, starts)| starts.len());
    places.truncate(EXCERPT_WORDS);

    let score = |from: usize| {
        places
            .iter()
            .filter(|(len, starts)| {
                let next = starts.partition_point(|&at| at < from);
                starts.get(next).is_some_and(|at| {
                    (at + len + EXCERPT_TRAIL_CHARS).min(text.len()) <= from + EXCERPT_CHARS
                })
            })
            .map(|(_, starts)| 1.0 / (starts.len() as f64).sqrt())
            .sum::<f64>()
    };
    let last = chars.len().saturating_sub(EXCERPT_CHARS);
    let mut best = (0, score(0));
    let mut candidates: Vec<usize> = places
        .iter()
        .flat_map(|(_, starts)| starts.iter().copied())
        .collect();
    candidates.sort_unstable();
    for at in candidates {
        // Start at the line the word is in, or at a word a little before it.
        let earliest = at.saturating_sub(EXCERPT_LEAD_CHARS);
        let start = (earliest..at)
            .rev()
            .find(|&i| chars[i] == '\n')
            .or_else(|| {
                (earliest..earliest + (at - earliest) / 2).find(|&i| chars[i].is_whitespace())
            })
            .map_or(earliest, |i| i + 1);
        // Near the end, start early enough to fill the excerpt.
        let start = if start > last {
            (last..start)
                .find(|&i| i == 0 || chars[i - 1].is_whitespace())
                .unwrap_or(last)
        } else {
            start
        };
        let here = score(start);
        if here > best.1 + 1e-9 {
            best = (start, here);
        }
    }
    best.0
}

/// The excerpt a hit shows: the section of a page that matched, while its
/// byte range still fits this version of the content, otherwise the whole
/// text, cut to the part that holds the words of `query`.
pub(crate) fn hit_excerpt(hit: &SearchResult, query: &str) -> (String, bool) {
    let section = hit
        .matched_section
        .as_ref()
        .filter(|section| section.page_version == hit.version)
        .and_then(|section| {
            hit.content.get(
                usize::try_from(section.byte_start).ok()?
                    ..usize::try_from(section.byte_end).ok()?,
            )
        })
        .filter(|text| !text.trim().is_empty());
    let shown = section.unwrap_or(&hit.content).trim();
    let chars: Vec<char> = shown.chars().collect();
    let start = if chars.len() > EXCERPT_CHARS {
        best_excerpt_start(&chars, query)
    } else {
        0
    };
    let (text, cut) = if start == 0 {
        clip_chars(shown, EXCERPT_CHARS)
    } else {
        let rest: String = chars[start..].iter().collect();
        let (text, _) = clip_chars(&rest, EXCERPT_CHARS);
        (format!("\u{2026}{text}"), true)
    };
    (
        text,
        cut || section.is_some_and(|s| s.len() < hit.content.len()),
    )
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QueryHit {
    /// Opaque tool identifier for follow-up calls. Preserve it verbatim; it
    /// may contain a local path, so never use it as a citation label and
    /// never invent a URL for it. Cite `title` instead.
    pub source_id: String,
    /// Human-readable source title. Cite this value when referencing the hit.
    pub title: String,
    pub content: String,
    pub is_archived: bool,
    pub pending_revision: bool,
    /// The day this was last changed, as YYYY-MM-DD. When two hits disagree,
    /// the later one is more likely what is true now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated: Option<String>,
    /// True for a page whose sources changed since it was written, or with a
    /// sentence that waits for the person's answer: it may still say what is
    /// no longer true. Left out otherwise.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub waiting_for_update: bool,
    /// True for a memory that only says what the person asked or left open. It
    /// is not a fact and nothing was decided: never state it, or what it takes
    /// for granted, as true. Left out otherwise.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub open_question: bool,
    /// Another AI tool that saved this memory, such as "Claude Code". Left out
    /// when this tool saved it, or when the tool is not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_from: Option<String>,
}

/// The AI tool a memory was saved from, when it is another one than `caller`.
/// Never for a page: many tools may have had a hand in one.
pub(crate) fn saved_from(hit: &SearchResult, caller: &str) -> Option<&'static str> {
    if hit.source != "memory" {
        return None;
    }
    wenlan_types::saved_from::saved_from_another_tool(hit.source_agent.as_deref(), caller)
}

/// The day of a hit's last change on this computer, or `None` when it is not known.
pub(crate) fn updated_day(unix_seconds: i64) -> Option<String> {
    (unix_seconds > 0)
        .then(|| chrono::DateTime::from_timestamp(unix_seconds, 0))
        .flatten()
        .map(|at| {
            at.with_timezone(&chrono::Local)
                .format("%Y-%m-%d")
                .to_string()
        })
}

impl QueryHit {
    /// `hit` as shown for `query`, whose words pick the excerpt.
    fn of(hit: &SearchResult, query: &str) -> Self {
        Self {
            source_id: hit.source_id.clone(),
            title: hit.title.clone(),
            // An excerpt, marked when shortened; read_page has the whole page.
            content: {
                let (excerpt, cut) = hit_excerpt(hit, query);
                if cut {
                    if hit.source == "page" {
                        format!("{excerpt} [shortened; read_page reads the whole page]")
                    } else {
                        format!("{excerpt} [shortened]")
                    }
                } else {
                    excerpt
                }
            },
            is_archived: hit.is_archived,
            pending_revision: hit.pending_revision,
            updated: updated_day(hit.last_modified),
            waiting_for_update: hit.waiting_for_update,
            open_question: hit.open_question,
            saved_from: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QueryRecallOutput {
    pub results: Vec<QueryHit>,
    pub supplemental_pages: Vec<QueryHit>,
    /// Pages the supplemental pages link to, each cut to its first paragraph.
    /// Left out when there are none, so older readers see the same shape.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub linked_pages: Vec<QueryLinkedPage>,
    /// How to use `saved_from`. Left out when no result has it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_from_note: Option<String>,
    /// Set when the search could only match words. Left out otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QueryLinkedPage {
    pub id: String,
    pub title: String,
    pub point: String,
    pub linked_from: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub waiting_for_update: bool,
}

/// What `read_page` leaves out: Wenlan's own bookkeeping, which made a
/// one-paragraph page ten times its size and grew with every edit. Locally
/// `get_page_revisions` still lists the versions.
pub fn trim_page_read(read: &mut serde_json::Value) {
    fn drop_keys(value: &mut serde_json::Value, keys: &[&str]) {
        if let Some(object) = value.as_object_mut() {
            object.retain(|key, value| !value.is_null() && !keys.contains(&key.as_str()));
        }
    }
    let page = &mut read["page"];
    for citation in page["citations"].as_array_mut().into_iter().flatten() {
        // "verified" also covers a source that only shares the words. The name
        // of the model goes, but that no model has read the source stays said.
        let read_by_model = citation["checked_by"]
            .as_str()
            .is_some_and(|by| !by.starts_with("unread/"));
        if citation["status"] == "verified" && !read_by_model {
            citation["checked"] = serde_json::json!(false);
        }
        drop_keys(
            citation,
            &[
                "cited_version",
                "cited_digest",
                "score",
                "words",
                "checked_by",
            ],
        );
        // Only the weaker case says so: backed by the paragraph, not the sentence.
        if citation["scope"] == "sentence" {
            drop_keys(citation, &["scope"]);
        }
    }
    drop_keys(page, &["changelog"]);
    for source in read["sources"].as_array_mut().into_iter().flatten() {
        // A null memory says the source can't be read, so it stays.
        drop_keys(&mut source["source"], &["page_id", "link_reason"]);
        if !source["memory"].is_object() {
            continue;
        }
        drop_keys(
            &mut source["memory"],
            &[
                "access_count",
                "changelog",
                "chunk_count",
                "confidence",
                "enrichment_status",
                "entity_id",
                "stability",
                "supersede_mode",
                "version",
            ],
        );
    }
}

pub fn project_recall(
    response: &SearchMemoryResponse,
    query: &str,
    caller: &str,
) -> QueryRecallOutput {
    let results: Vec<QueryHit> = response
        .results
        .iter()
        .map(|hit| QueryHit {
            saved_from: saved_from(hit, caller).map(str::to_string),
            ..QueryHit::of(hit, query)
        })
        .collect();
    let saved_from_note = results
        .iter()
        .any(|hit| hit.saved_from.is_some())
        .then(|| wenlan_types::saved_from::SAVED_FROM_NOTE.to_string());
    QueryRecallOutput {
        results,
        saved_from_note,
        supplemental_pages: response
            .supplemental_pages
            .as_deref()
            .unwrap_or_default()
            .iter()
            .map(|hit| QueryHit::of(hit, query))
            .collect(),
        linked_pages: response
            .linked_pages
            .as_deref()
            .unwrap_or_default()
            .iter()
            .map(|page| QueryLinkedPage {
                id: page.id.clone(),
                title: page.title.clone(),
                point: page.point.clone(),
                linked_from: page.linked_from.clone(),
                updated: page.updated.clone(),
                waiting_for_update: page.waiting_for_update,
            })
            .collect(),
        note: response
            .words_only
            .then(|| wenlan_types::responses::WORDS_ONLY_NOTE.to_string()),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum QueryBriefState {
    SpaceNotResolved,
    BriefNotCreated,
    Ready,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QueryBriefItem {
    /// The item's `item_id` for a write; only on a connection that may write.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The item's `expected_version` for a write; comes with `id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<i64>,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
    pub gate: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QueryBrief {
    /// The `expected_version` for a new summary; only on a connection that
    /// may write.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brief_version: Option<i64>,
    pub last_session_summary: String,
    pub active: Vec<QueryBriefItem>,
    pub backlog: Vec<QueryBriefItem>,
    /// Work items left out so the reply stays readable whole (newest first,
    /// so these are the oldest). Zero when every item is shown.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub items_not_shown: u32,
    /// Pass this as `offset` to brief to read the next items.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<usize>,
}

fn is_zero(value: &u32) -> bool {
    *value == 0
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QueryRelatedContext {
    pub query: String,
    pub results: Vec<QueryHit>,
    /// Set when the search could only match words. Left out otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QueryBriefOutput {
    pub state: QueryBriefState,
    pub space: Option<String>,
    pub brief: Option<QueryBrief>,
    pub related_context: Option<QueryRelatedContext>,
    /// Pages in the Space that rely on code that changed or went missing.
    /// `None` when no page in the Space relies on code.
    pub code_basis_pending: Option<u32>,
    /// While the library is new: how many pages exist, how many items wait to
    /// be written into pages, and the user's next step. `None` once the
    /// library is established.
    pub getting_started: Option<QueryGettingStarted>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum QueryGettingStartedStep {
    /// Add notes, files or past AI chats in the Wenlan app.
    AddMaterial,
    /// Have a connected coding AI tool (or the app) write the waiting items into pages.
    WritePages,
    /// An AI tool is writing them now.
    Writing,
    /// Ask about the pages; recall answers.
    Ask,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QueryGettingStarted {
    pub pages: u32,
    pub waiting: u32,
    pub held: u32,
    pub next: QueryGettingStartedStep,
}

impl From<&wenlan_types::GettingStarted> for QueryGettingStarted {
    fn from(getting_started: &wenlan_types::GettingStarted) -> Self {
        use wenlan_types::GettingStartedStep as Step;
        Self {
            pages: getting_started.pages,
            waiting: getting_started.waiting,
            held: getting_started.held,
            next: match getting_started.next {
                Step::AddMaterial => QueryGettingStartedStep::AddMaterial,
                Step::WritePages => QueryGettingStartedStep::WritePages,
                Step::Writing => QueryGettingStartedStep::Writing,
                Step::Ask => QueryGettingStartedStep::Ask,
            },
        }
    }
}

/// `writes` adds the ids and versions a change to the Brief needs.
pub fn project_brief(
    response: &BriefReadResponse,
    offset: usize,
    asked: Option<&str>,
    writes: bool,
) -> Result<QueryBriefOutput, &'static str> {
    let brief = match response.state {
        BriefReadState::SpaceNotResolved | BriefReadState::BriefNotCreated => None,
        BriefReadState::Ready => {
            let brief = response
                .brief
                .as_ref()
                .ok_or("ready Brief response omitted brief")?;
            let pinned = asked_item(brief, asked);
            let mut kept = 0usize;
            let mut used = 0usize;
            let mut seen = 0usize;
            let mut full = false;
            let project = |item: &wenlan_types::BriefItem, text: String| QueryBriefItem {
                id: writes.then(|| item.id.clone()),
                version: writes.then_some(item.version),
                text,
                details: item.details.clone(),
                gate: item.gate.clone(),
            };
            let mut select = |items: &[wenlan_types::BriefItem]| {
                let mut out = Vec::new();
                // The asked-for item leads its list, whole, outside the
                // offset and the budget.
                if let Some(item) = pinned.filter(|p| items.iter().any(|i| i.id == p.id)) {
                    out.push(project(item, item.text.trim().to_string()));
                }
                for item in newest_first(items, pinned.map(|p| p.id.as_str())) {
                    seen += 1;
                    if seen <= offset || full {
                        continue;
                    }
                    let (text, _) = clip_chars(&item.text, BRIEF_ITEM_CHARS);
                    let cost = estimate_tokens(&text)
                        + if writes { estimate_tokens(&item.id) } else { 0 }
                        + item.details.as_deref().map_or(0, estimate_tokens)
                        + item.gate.as_deref().map_or(0, estimate_tokens);
                    if kept > 0 && used + cost > REPLY_BUDGET_TOKENS / 2 {
                        full = true;
                        continue;
                    }
                    used += cost;
                    kept += 1;
                    out.push(project(item, text));
                }
                out
            };
            let active = select(&brief.active);
            let backlog = select(&brief.backlog);
            let total = brief.active.len() + brief.backlog.len() - usize::from(pinned.is_some());
            let not_shown = total.saturating_sub(offset + kept);
            Some(QueryBrief {
                brief_version: writes.then_some(brief.version),
                last_session_summary: clip_chars(&brief.last_session_summary, BRIEF_SUMMARY_CHARS)
                    .0,
                active,
                backlog,
                items_not_shown: u32::try_from(not_shown).unwrap_or(u32::MAX),
                next_offset: (not_shown > 0).then_some(offset + kept),
            })
        }
    };

    let related_context = (response.state != BriefReadState::SpaceNotResolved)
        .then_some(response.related_context.as_ref())
        .flatten()
        .map(|related| QueryRelatedContext {
            query: related.query.clone(),
            results: related
                .results
                .iter()
                .map(|hit| QueryHit::of(hit, &related.query))
                .collect(),
            note: related
                .words_only
                .then(|| wenlan_types::responses::WORDS_ONLY_NOTE.to_string()),
        });

    Ok(QueryBriefOutput {
        state: match response.state {
            BriefReadState::SpaceNotResolved => QueryBriefState::SpaceNotResolved,
            BriefReadState::BriefNotCreated => QueryBriefState::BriefNotCreated,
            BriefReadState::Ready => QueryBriefState::Ready,
        },
        space: response.space.clone(),
        brief,
        related_context,
        // A Space with no Brief yet can still have notes that rely on code.
        code_basis_pending: matches!(
            response.state,
            BriefReadState::Ready | BriefReadState::BriefNotCreated
        )
        .then_some(response.code_basis_pending)
        .flatten(),
        getting_started: response
            .getting_started
            .as_ref()
            .map(QueryGettingStarted::from),
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QuerySourceMemory {
    /// Human-readable source title. Cite this value when referencing the source.
    pub title: String,
    pub content: String,
    pub is_archived: bool,
    pub pending_revision: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_hold: Option<String>,
}

impl From<&wenlan_types::MemoryItem> for QuerySourceMemory {
    fn from(memory: &wenlan_types::MemoryItem) -> Self {
        Self {
            title: memory.title.clone(),
            content: memory.content.clone(),
            is_archived: memory.is_archived,
            pending_revision: memory.pending_revision,
            on_hold: memory
                .on_hold
                .as_ref()
                .map(|reason| wenlan_types::memory::on_hold_line(reason, Some(&memory.content))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QueryPageSource {
    /// Opaque tool identifier for follow-up calls. Preserve it verbatim; it
    /// may contain a local path, so never use it as a citation label and
    /// never invent a URL for it. Cite the memory `title` instead.
    pub source_id: String,
    pub memory: Option<QuerySourceMemory>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QueryPageSourcesOutput {
    pub page_id: String,
    pub sources: Vec<QueryPageSource>,
}

pub fn project_page_sources(
    page_id: &str,
    sources: &[PageSourceWithMemory],
) -> QueryPageSourcesOutput {
    QueryPageSourcesOutput {
        page_id: page_id.to_string(),
        sources: sources
            .iter()
            // A missing memory may be outside the granted Space, not deleted.
            // Do not reveal its identifier through the public projection.
            .filter(|source| source.memory.is_some())
            .map(|source| QueryPageSource {
                source_id: source.source.memory_source_id.clone(),
                memory: source.memory.as_ref().map(QuerySourceMemory::from),
            })
            .collect(),
    }
}

fn schema_for<T: JsonSchema>() -> Arc<serde_json::Map<String, serde_json::Value>> {
    let value = serde_json::to_value(schemars::schema_for!(T))
        .expect("query-only DTO schema must serialize");
    Arc::new(
        value
            .as_object()
            .expect("query-only DTO schema must be an object")
            .clone(),
    )
}

pub fn output_schema(tool_name: &str) -> Option<Arc<serde_json::Map<String, serde_json::Value>>> {
    match tool_name {
        "brief" => Some(schema_for::<QueryBriefOutput>()),
        "recall" => Some(schema_for::<QueryRecallOutput>()),
        "get_page_sources" => Some(schema_for::<QueryPageSourcesOutput>()),
        "read_space_rules" => Some(schema_for::<QuerySpaceRulesOutput>()),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QuerySpaceRulesOutput {
    pub space_id: String,
    pub space_name: String,
    pub rules_page_id: Option<String>,
    pub lines: Vec<QuerySpaceRuleLine>,
    /// The repository's own AGENTS.md for a Space tied to one, as its people
    /// wrote it. Follow it in this project with the lines above.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_rules: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QuerySpaceRuleLine {
    pub id: String,
    pub kind: String,
    pub text: String,
    pub source_page_id: String,
    pub source_page_title: String,
    pub source_revision: i64,
    pub source_revision_at: i64,
    pub source_quote: String,
    /// `written_by_you`: the person wrote this rule themselves on that page.
    /// `saved`: the person asked for it to be saved; `saved_from` says where
    /// the save came from. `from_page`: Wenlan took it from that page and
    /// the person accepted it.
    pub source: String,
    /// For a `saved` rule: the AI tool the save came from, or `terminal`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saved_from: Option<String>,
}

pub fn project_space_rules(response: &SpaceRulesResponse) -> QuerySpaceRulesOutput {
    QuerySpaceRulesOutput {
        space_id: response.space_id.clone(),
        space_name: response.space_name.clone(),
        rules_page_id: response.rules_page_id.clone(),
        lines: response
            .lines
            .iter()
            .map(|line| QuerySpaceRuleLine {
                id: line.id.clone(),
                kind: line.kind.as_str().to_string(),
                text: line.text.clone(),
                source_page_id: line.source_page_id.clone(),
                source_page_title: line.source_page_title.clone(),
                source_revision: line.source_revision,
                source_revision_at: line.source_revision_at,
                source_quote: line.source_quote.clone(),
                source: if line.hand_written {
                    "written_by_you"
                } else if line.saved_from.is_some() {
                    // Never "written by you": Wenlan knows where a save
                    // came from, not who spoke (UX-SKILL-14).
                    "saved"
                } else {
                    "from_page"
                }
                .to_string(),
                saved_from: line.saved_from.clone(),
            })
            .collect(),
        repo_rules: response.repo_rules.clone(),
    }
}

/// `items` as a JSON list with one item on each line: indenting every field
/// costs the AI tool tokens in each later turn of the chat.
pub(crate) fn json_lines<T: serde::Serialize>(items: &[T]) -> serde_json::Result<String> {
    let lines = items
        .iter()
        .map(serde_json::to_string)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(if lines.is_empty() {
        "[]".to_string()
    } else {
        format!("[\n{}\n]", lines.join(",\n"))
    })
}

#[cfg(test)]
mod space_rules_tests {
    use super::{output_schema, project_space_rules};
    use wenlan_types::{SkillLine, SkillLineKind, SpaceRulesResponse};

    #[test]
    fn query_space_rules_projection_preserves_grounding_and_has_a_schema() {
        let response = SpaceRulesResponse {
            space_id: "space-1".into(),
            space_name: "Research".into(),
            rules_page_id: Some("rules-1".into()),
            saved_rules_page_ids: Vec::new(),
            repo_rules: None,
            lines: vec![SkillLine {
                id: "rule-1".into(),
                kind: SkillLineKind::Rule,
                text: "Keep the source quote with the approved rule.".into(),
                source_page_id: "page-1".into(),
                source_page_title: "Working agreements".into(),
                source_revision: 7,
                source_revision_at: 1_700_000_000,
                source_quote: "Keep the source quote".into(),
                person_edited: false,
                general: false,
                hand_written: false,
                saved_from: None,
                saved_by: None,
            }],
        };

        let projected = project_space_rules(&response);
        assert_eq!(projected.space_id, "space-1");
        assert_eq!(projected.lines[0].source_page_title, "Working agreements");
        assert_eq!(projected.lines[0].source_revision, 7);
        assert_eq!(projected.lines[0].source_quote, "Keep the source quote");
        assert_eq!(projected.lines[0].source, "from_page");
        assert!(output_schema("read_space_rules").is_some());
    }

    #[test]
    fn ux_skill_10_a_rule_the_person_wrote_is_marked_written_by_you() {
        // Typed from the daemon's wire form, as the tool receives it.
        let response: SpaceRulesResponse = serde_json::from_value(serde_json::json!({
            "space_id": "space-1",
            "space_name": "Research",
            "rules_page_id": null,
            "lines": [{
                "id": "rule-1",
                "kind": "rule",
                "text": "Use the merge queue.",
                "source_page_id": "page-1",
                "source_page_title": "Git",
                "source_revision": 3,
                "source_revision_at": 1_700_000_000,
                "source_quote": "Use the merge queue.",
                "person_edited": true,
                "hand_written": true
            }]
        }))
        .unwrap();
        assert_eq!(response.lines[0].kind, SkillLineKind::Rule);
        let projected = project_space_rules(&response);
        assert_eq!(projected.lines[0].source, "written_by_you");
        assert_eq!(projected.lines[0].source_page_title, "Git");
    }
}

#[cfg(test)]
#[test]
fn ux_find_10_a_hit_says_its_day_and_whether_the_page_waits() {
    let mut hit = wenlan_types::SearchResult {
        source: "page".into(),
        last_modified: 1_763_294_400,
        waiting_for_update: true,
        ..Default::default()
    };
    let shown = serde_json::to_value(QueryHit::of(&hit, "")).unwrap();
    assert_eq!(shown["updated"], "2025-11-16");
    assert_eq!(shown["waiting_for_update"], true);
    // Nothing to say is left out, so older readers see the same shape.
    hit.waiting_for_update = false;
    hit.last_modified = 0;
    let shown = serde_json::to_value(QueryHit::of(&hit, "")).unwrap();
    assert!(shown.get("updated").is_none() && shown.get("waiting_for_update").is_none());
}

#[cfg(test)]
#[test]
fn ux_find_11_a_hit_says_it_is_only_a_question() {
    let mut hit = wenlan_types::SearchResult {
        source: "memory".into(),
        open_question: true,
        ..Default::default()
    };
    let shown = serde_json::to_value(QueryHit::of(&hit, "")).unwrap();
    assert_eq!(shown["open_question"], true);
    hit.open_question = false;
    let shown = serde_json::to_value(QueryHit::of(&hit, "")).unwrap();
    assert!(shown.get("open_question").is_none());
}

#[cfg(test)]
#[test]
fn a_long_hit_shows_the_part_with_the_words() {
    let filler = "The guide checks the shed and notes it in the log. ".repeat(40);
    let mut hit = wenlan_types::SearchResult {
        source: "page".into(),
        content: format!(
            "# Handbook\n\n{filler}\n\n## Wind limits\n\nChildren stay ashore from force 4.\n\n{filler}"
        ),
        ..Default::default()
    };
    let (text, cut) = hit_excerpt(&hit, "wind limit for children");
    assert!(cut && text.contains("ashore from force 4"), "{text}");
    assert!(text.starts_with("\u{2026}## Wind limits"), "{text}");
    assert!(text.chars().count() <= EXCERPT_CHARS + 2);
    // Words the opening holds just as well, or no known word: the opening.
    for query in ["guide log", "zebra", "", "?!"] {
        assert!(hit_excerpt(&hit, query).0.starts_with("# Handbook"));
    }
    // Case and script do not matter.
    hit.content = format!(
        "{}\n\u{98A8}\u{901F}\u{9650}\u{5236} 4",
        "\u{5C71}".repeat(900)
    );
    let (text, _) = hit_excerpt(&hit, "\u{98A8}\u{901F}");
    assert!(text.contains("\u{98A8}\u{901F}"), "{text}");
    // A whole question in Chinese, with no spaces in it.
    let (text, _) = hit_excerpt(
        &hit,
        "\u{98A8}\u{901F}\u{9650}\u{5236}\u{662F}\u{591A}\u{5C11}\u{FF1F}",
    );
    assert!(text.contains("\u{98A8}\u{901F}"), "{text}");
    // What follows a found word is shown even when another word stands well
    // before it, and a long question keeps its rare words.
    hit.content = format!(
        "{filler}\n\nMost children come in June. {}\n\n## Wind limits\n\nThey stay ashore from force 4.\n\n{filler}",
        "They like the boats. ".repeat(26)
    );
    for query in [
        "wind limit for children",
        "ask bay can day eel fog gin hat ink jar key lid map net oar pea quay rye strong wind",
    ] {
        let (text, _) = hit_excerpt(&hit, query);
        assert!(text.contains("ashore from force 4"), "{query}: {text}");
    }
    // The last words of one long paragraph.
    hit.content = format!("{}The harbour master is Priya.", filler.repeat(2));
    let (text, _) = hit_excerpt(&hit, "Who is the harbour master?");
    assert!(text.ends_with("harbour master is Priya."), "{text}");
    assert!(text.chars().count() > EXCERPT_CHARS - 30, "{text}");
    // A Latin name inside Chinese text, and a two-letter name.
    let hills = "\u{5C71}".repeat(900);
    hit.content = format!("{hills}\u{7528}Tailscale\u{9023}\u{5230} Q3{hills}");
    for query in ["tailscale", "Q3"] {
        assert!(hit_excerpt(&hit, query).0.contains("Tailscale"), "{query}");
    }
    // A short text is whole.
    hit.content = "Wind stops tours.".into();
    assert_eq!(
        hit_excerpt(&hit, "tours"),
        ("Wind stops tours.".into(), false)
    );
}

#[cfg(test)]
#[test]
fn shortened_hits_name_the_right_full_read_tool() {
    let mut hit = wenlan_types::SearchResult {
        source: "memory".into(),
        content: "x".repeat(EXCERPT_CHARS + 1),
        ..Default::default()
    };
    assert!(QueryHit::of(&hit, "").content.ends_with("[shortened]"));
    hit.source = "page".into();
    assert!(QueryHit::of(&hit, "")
        .content
        .contains("read_page reads the whole page"));
}

#[cfg(test)]
mod hold_tests {
    use super::QuerySourceMemory;

    /// UX-MEM-7: an AI tool reads a held memory's line spoken to you, with
    /// what Wenlan has and what the tool now says, and no internal id.
    #[test]
    fn ux_mem_7_a_held_source_names_both_versions_without_an_id() {
        let memory: wenlan_types::MemoryItem = serde_json::from_value(serde_json::json!({
            "source_id": "mem_disk", "title": "Disk pressure",
            "content": "Disk pressure regrows: no shared Cargo target folder.",
            "summary": null, "memory_type": "fact", "source_agent": null, "confidence": null,
            "confirmed": false, "pinned": false, "supersedes": null, "last_modified": 0,
            "chunk_count": 1, "enrichment_status": "done", "supersede_mode": "hide",
            "access_count": 0,
            "on_hold": "Codex remembers it differently: Disk pressure no longer regrows."
        }))
        .unwrap();
        let line = QuerySourceMemory::from(&memory).on_hold.unwrap();
        assert!(line.contains("Wenlan has: Disk pressure regrows: no shared Cargo target folder. Codex now says: Disk pressure no longer regrows."), "{line}");
        assert!(line.contains("until you decide"), "{line}");
        assert!(!line.contains("mem_"), "{line}");
        assert!(!line.contains("the person"), "{line}");
    }
}

#[cfg(test)]
mod page_read_tests {
    #[test]
    fn ux_find_14_a_page_read_keeps_the_text_and_leaves_out_the_bookkeeping() {
        let mut read = serde_json::json!({
            "page": {
                "id": "page_1", "title": "Plan", "content": "Free entry. [1]", "version": 5,
                "summary": null, "user_edited": false,
                "stale_reason": "source_changed", "update_waiting": true, "changelog": "[{\"version\":2}]",
                "citations": [{
                    "occurrence": 1, "marker": 1, "locator": "mem_1", "status": "verified",
                    "score": 1.0, "scope": "sentence", "cited_version": 1, "cited_digest": "ab",
                    "words": true, "checked_by": "on-device/source-quotes-v2"
                }]
            },
            "sources": [
                {
                    "source": { "page_id": "page_1", "memory_source_id": "mem_1", "linked_at": 7 },
                    "memory": {
                        "source_id": "mem_1", "content": "Free entry.", "confirmed": false,
                        "summary": null, "changelog": "[]", "confidence": 0.7, "access_count": 3
                    }
                },
                { "source": { "memory_source_id": "mem_gone" }, "memory": null }
            ]
        });
        super::trim_page_read(&mut read);
        assert_eq!(
            read,
            serde_json::json!({
                "page": {
                    "id": "page_1", "title": "Plan", "content": "Free entry. [1]", "version": 5,
                    "user_edited": false, "stale_reason": "source_changed",
                    "update_waiting": true,
                    "citations": [{
                        "occurrence": 1, "marker": 1, "locator": "mem_1", "status": "verified"
                    }]
                },
                "sources": [
                    {
                        "source": { "memory_source_id": "mem_1", "linked_at": 7 },
                        "memory": {
                            "source_id": "mem_1", "content": "Free entry.", "confirmed": false
                        }
                    },
                    { "source": { "memory_source_id": "mem_gone" }, "memory": null }
                ]
            })
        );
    }

    #[test]
    fn ux_find_14_a_page_read_says_which_sources_no_model_has_read() {
        let citation = |status: &str, checked_by: serde_json::Value| serde_json::json!({ "marker": 1, "status": status, "checked_by": checked_by });
        let mut read = serde_json::json!({ "page": { "citations": [
            citation("verified", serde_json::json!("on-device/source-quotes-v2")),
            citation("verified", serde_json::Value::Null),
            citation("verified", serde_json::json!("unread/source-quotes-v2")),
            citation("unverified", serde_json::Value::Null),
        ] }, "sources": [] });
        super::trim_page_read(&mut read);
        assert_eq!(
            read["page"]["citations"],
            serde_json::json!([
                { "marker": 1, "status": "verified" },
                { "marker": 1, "status": "verified", "checked": false },
                { "marker": 1, "status": "verified", "checked": false },
                { "marker": 1, "status": "unverified" },
            ])
        );
    }
}
