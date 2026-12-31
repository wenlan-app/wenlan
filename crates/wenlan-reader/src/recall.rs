// SPDX-License-Identifier: Apache-2.0

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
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
        let pages = best(pages, 3);
        let linked = self.linked_pages(grant, &pages, args.space.as_deref(), &args.query);
        let mut reply = json!({
            "results": results,
            "supplemental_pages": pages,
            "note": note,
        });
        if !linked.is_empty() {
            reply["linked_pages"] = json!(linked);
        }
        if let Some(note) = saved_from_note {
            reply["saved_from_note"] = note.into();
        }
        Ok(reply)
    }
    fn linked_pages(
        &self,
        grant: &Connection,
        hits: &[Hit<'_>],
        space: Option<&str>,
        query: &str,
    ) -> Vec<Value> {
        if query == "recent context" {
            return Vec::new();
        }
        let hit_ids: BTreeSet<_> = hits.iter().map(|h| h.source_id).collect();
        let mut order: Vec<&str> = Vec::new();
        let mut from: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for hit in hits {
            let Some(page) = self.pages.get(hit.source_id) else {
                continue;
            };
            for label in wikilinks(&page.at.page.body) {
                let candidates: Vec<_> = self
                    .pages
                    .iter()
                    .filter(|(_, p)| {
                        grant.sees(p.at.space())
                            && matches_space(p.at.space(), space)
                            && p.at.page.title.trim().to_lowercase() == label.trim().to_lowercase()
                    })
                    .collect();
                let same: Vec<_> = candidates
                    .iter()
                    .filter(|(_, p)| p.at.space() == page.at.space())
                    .collect();
                let target = if same.len() == 1 {
                    Some(same[0].0.as_str())
                } else if !same.is_empty() {
                    None
                } else {
                    let qualified = label.rmatch_indices('/').find_map(|(at, _)| {
                        let named_space = label[..at].trim().to_lowercase();
                        let named_title = label[at + 1..].trim().to_lowercase();
                        let named: Vec<_> = self
                            .pages
                            .iter()
                            .filter(|(_, p)| {
                                grant.sees(p.at.space())
                                    && matches_space(p.at.space(), space)
                                    && p.at
                                        .space()
                                        .is_some_and(|s| s.trim().to_lowercase() == named_space)
                                    && p.at.page.title.trim().to_lowercase() == named_title
                            })
                            .collect();
                        (named.len() == 1).then(|| named[0].0.as_str())
                    });
                    qualified.or_else(|| (candidates.len() == 1).then(|| candidates[0].0.as_str()))
                };
                let Some(id) = target.filter(|id| !hit_ids.contains(id)) else {
                    continue;
                };
                let sources = from.entry(id).or_default();
                if sources.is_empty() {
                    order.push(id);
                }
                if !sources.contains(&hit.title) {
                    sources.push(hit.title);
                }
            }
        }
        order.sort_by_key(|id| Reverse(from.get(id).map_or(0, Vec::len)));
        order.into_iter().take(2).map(|id| {
            let page = &self.pages[id];
            let text = self.redact_links(grant, &page.at.page.body);
            let point = page_point(&text);
            let mut value = json!({"id": id, "title": page.at.page.title, "point": point, "linked_from": from[id]});
            if let Some(at) = version::ts_key(page.modified()) {
                value["updated"] = at.date_naive().to_string().into();
            }
            value
        }).collect()
    }
}

fn wikilinks(body: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut fenced = false;
    for line in body.lines() {
        if line.trim_start().starts_with("```") || line.trim_start().starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        let mut inline = false;
        let mut rest = line;
        while !rest.is_empty() {
            if rest.starts_with('`') {
                inline = !inline;
                rest = &rest[1..];
                continue;
            }
            if !inline && rest.starts_with("[[") {
                if let Some(end) = rest.find("]]") {
                    let label = rest[2..end].split(['|', '#']).next().unwrap_or("").trim();
                    if !label.is_empty() && !label.contains('[') && !label.contains(']') {
                        out.push(label);
                    }
                    rest = &rest[end + 2..];
                    continue;
                }
            }
            if (rest.starts_with('!') || rest.starts_with('\\')) && rest[1..].starts_with("[[") {
                if let Some(end) = rest.find("]]") {
                    rest = &rest[end + 2..];
                    continue;
                }
            }
            rest = &rest[rest.chars().next().unwrap().len_utf8()..];
        }
    }
    out
}

fn page_point(content: &str) -> String {
    let mut lines = Vec::new();
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() {
            if lines.is_empty() {
                continue;
            } else {
                break;
            }
        }
        if lines.is_empty() && (line.starts_with('#') || line == "---" || line.starts_with("<!--"))
        {
            continue;
        }
        lines.push(line);
    }
    let point = lines.join(" ");
    if point.chars().count() <= 600 {
        return point;
    }
    format!(
        "{}…",
        point.chars().take(600).collect::<String>().trim_end()
    )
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
