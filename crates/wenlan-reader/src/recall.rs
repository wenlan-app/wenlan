// SPDX-License-Identifier: Apache-2.0

use std::cmp::Reverse;
use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::json;
use wenlan_format::version;
use wenlan_types::memory::about_the_person;

use crate::{arguments, matches_space, memory_title, Connection, Copy, Reply, BAD_ARGUMENTS};

#[derive(Deserialize)]
struct RecallArgs {
    query: String,
    #[serde(alias = "domain")]
    space: Option<String>,
    memory_type: Option<String>,
    limit: Option<Limit>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Limit {
    Number(usize),
    Text(String),
}

impl RecallArgs {
    fn limit(&self) -> Result<usize, &'static str> {
        let value = match &self.limit {
            None => 10,
            Some(Limit::Number(n)) => *n,
            Some(Limit::Text(s)) => s.parse().map_err(|_| BAD_ARGUMENTS)?,
        };
        Ok(value.clamp(1, 100))
    }

    fn includes(&self, kind: Option<&str>) -> bool {
        match self.memory_type.as_deref() {
            None => true,
            Some("profile") => about_the_person(kind),
            Some("knowledge") => matches!(kind, Some("fact" | "lesson" | "gotcha")),
            Some(filter) => kind.is_some_and(|k| k.eq_ignore_ascii_case(filter)),
        }
    }
}

#[derive(Serialize)]
struct Hit<'a> {
    source_id: &'a str,
    title: &'a str,
    content: String,
    is_archived: bool,
    pending_revision: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    updated: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    open_question: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    saved_from: Option<&'static str>,
}

impl Copy {
    pub(super) fn recall(&self, grant: &Connection, args: &str, sent: &str) -> Reply {
        let args: RecallArgs = arguments(args)?;
        let limit = args.limit()?;
        let words = query_words(&args.query);
        let visible = |space| grant.sees(space) && matches_space(space, args.space.as_deref());
        let mut results = Vec::new();
        let mut pages = Vec::new();
        for (id, m) in &self.memories {
            let file = &m.file;
            if visible(file.space.as_deref())
                && self.memory_visible(grant, m)
                && args.includes(file.kind.as_deref())
            {
                let question = file.other.get("is_open_question").and_then(|v| v.as_bool());
                if let Some(hit) = search(
                    &words,
                    id,
                    memory_title(m),
                    &self.redact_links(grant, &file.text),
                    &m.meta.ts,
                    question == Some(true),
                    false,
                ) {
                    let mut hit = hit;
                    hit.1.saved_from = wenlan_types::saved_from::saved_from_another_tool(
                        file.agent.as_deref(),
                        "web-ai",
                    );
                    results.push(hit);
                }
            }
        }
        for (id, page) in &self.pages {
            if visible(page.at.space()) {
                let file = &page.at.page;
                if let Some(hit) = search(
                    &words,
                    id,
                    &file.title,
                    &self.redact_links(grant, &file.body),
                    page.modified(),
                    false,
                    true,
                ) {
                    pages.push(hit);
                }
            }
        }
        let mut note = format!("From your online copy, sent {sent}. Matched by words only.");
        if self.damaged {
            note.push_str(" One item could not be read.");
        }
        let results = best(results, limit);
        let saved_from_note = results
            .iter()
            .any(|hit| hit.saved_from.is_some())
            .then_some(wenlan_types::saved_from::SAVED_FROM_NOTE);
        let mut reply = json!({
            "results": results,
            "supplemental_pages": best(pages, 3),
            "note": note,
        });
        if let Some(note) = saved_from_note {
            reply["saved_from_note"] = note.into();
        }
        Ok(reply)
    }
}

fn best(mut hits: Vec<(usize, Hit<'_>)>, limit: usize) -> Vec<Hit<'_>> {
    // The input is in id order. Keep that order for ties.
    hits.sort_by_key(|(score, _)| Reverse(*score));
    hits.into_iter().take(limit).map(|(_, hit)| hit).collect()
}

fn wide(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}')
}

/// Whole words for spaced text, adjacent pairs for scripts without spaces.
/// Keep the byte positions in the original text for a Unicode-safe excerpt.
fn words(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut chars = text.char_indices().peekable();
    std::iter::from_fn(move || {
        let (start, first) = chars.find(|(_, c)| c.is_alphanumeric())?;
        if wide(first) {
            let end = match chars.peek() {
                Some(&(at, c)) if wide(c) => at + c.len_utf8(),
                _ => start + first.len_utf8(),
            };
            return Some((start, &text[start..end]));
        }
        while chars
            .peek()
            .is_some_and(|(_, c)| c.is_alphanumeric() && !wide(*c))
        {
            chars.next();
        }
        let end = chars.peek().map_or(text.len(), |(at, _)| *at);
        Some((start, &text[start..end]))
    })
}

fn query_words(query: &str) -> BTreeSet<String> {
    const SKIP: &[&str] = &[
        "a", "an", "and", "are", "did", "do", "does", "for", "how", "i", "in", "is", "it", "my",
        "of", "on", "or", "our", "the", "to", "was", "we", "what", "when", "where", "which", "who",
        "with", "you",
    ];
    words(query)
        .map(|(_, word)| word.to_lowercase())
        .filter(|word| !SKIP.contains(&word.as_str()))
        .collect()
}

fn search<'a>(
    query: &BTreeSet<String>,
    id: &'a str,
    title: &'a str,
    text: &str,
    ts: &str,
    open_question: bool,
    page: bool,
) -> Option<(usize, Hit<'a>)> {
    let mut matched = BTreeSet::new();
    let mut first = None;
    for (at, word) in words(text) {
        if let Some(word) = query.get(&word.to_lowercase()) {
            matched.insert(word);
            first.get_or_insert(at);
        }
    }
    for (_, word) in words(title) {
        if let Some(word) = query.get(&word.to_lowercase()) {
            matched.insert(word);
        }
    }
    if matched.is_empty() {
        return None;
    }
    let hit = Hit {
        source_id: id,
        title,
        content: excerpt(text, first.unwrap_or(0), page),
        is_archived: false,
        pending_revision: false,
        updated: version::ts_key(ts).map(|at| at.date_naive().to_string()),
        open_question,
        saved_from: None,
    };
    Some((matched.len(), hit))
}

fn excerpt(text: &str, at: usize, page: bool) -> String {
    // Match the MCP hit size and leave room before the first matching word.
    let start = text[..at]
        .char_indices()
        .rev()
        .nth(119)
        .map_or(0, |(i, _)| i);
    let rest = text[start..].trim();
    let end = rest.char_indices().nth(600).map(|(i, _)| i);
    let mut result = String::new();
    if start > 0 {
        result.push('…');
    }
    result.push_str(rest[..end.unwrap_or(rest.len())].trim_end());
    if end.is_some() {
        result.push('…');
    }
    if start > 0 || end.is_some() {
        result.push_str(if page {
            " [shortened; read_page reads the whole page]"
        } else {
            " [shortened]"
        });
    }
    result
}
