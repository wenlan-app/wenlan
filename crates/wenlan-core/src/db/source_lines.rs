// SPDX-License-Identifier: Apache-2.0
//! Which lines of a page a source said before it changed.
//!
//! When a part of a source is cut, or a whole source goes, only the old text
//! can tell which lines of a page came from it: a heading, a list item or a
//! line that cites nothing names no source. So each change of a source notes
//! them while the old text is still there. Only the fingerprints of the page's
//! own lines are kept, each with a count of words, never a word of the source.
use super::{metadata_json, MemoryDB};
use crate::{pages::Page, WenlanError};
use std::collections::{BTreeMap, HashMap, HashSet};

fn sql(error: libsql::Error) -> WenlanError {
    WenlanError::VectorDb(format!("source lines: {error}"))
}

pub(super) fn key(page_id: &str) -> String {
    format!("page_source_lines:{page_id}")
}

/// A source's text, ready to be asked for one line after another.
pub(crate) struct SourceText {
    lowered: String,
    /// The words and the numbers of each.
    passages: Vec<(HashSet<String>, HashSet<String>)>,
}

impl SourceText {
    pub(crate) fn new(text: &str) -> Self {
        let text = text.replace('\r', "");
        Self {
            lowered: one_line(&text),
            passages: text
                .split("\n\n")
                .map(|part| (words(part), numbers(part)))
                .collect(),
        }
    }

    /// Whether one passage has the line, or half of its words and every number.
    pub(crate) fn says(&self, line: &str) -> bool {
        self.best(line).is_some()
    }

    /// How many words of the line the passage that says it has; all of them
    /// when it has the line as it is.
    pub(crate) fn best(&self, line: &str) -> Option<usize> {
        let line = one_line(&crate::authorship::bare(line));
        let line = line.trim_start_matches('#').trim();
        let whole = line.trim_end_matches(['.', '!', '?', ':', ';', ',']);
        let (words, numbers) = (words(line), numbers(line));
        if whole.is_empty() || stands_in(&self.lowered, whole) {
            return Some(words.len());
        }
        let passages = self.passages.iter();
        passages
            .filter(|(_, counted)| numbers.is_subset(counted))
            .map(|(said, _)| words.intersection(said).count())
            .max()
            .filter(|count| *count > 0 && count * 2 >= words.len())
    }
}

/// Whether `text` has `line`, not as a piece of a longer word or number.
fn stands_in(text: &str, line: &str) -> bool {
    let joins = |c: char| c.is_ascii_alphanumeric();
    text.match_indices(line).any(|(at, _)| {
        let (before, after) = (&text[..at], &text[at + line.len()..]);
        let mut next = after.chars();
        let goes_on = match next.next() {
            Some('.' | ',') => next.next().is_some_and(|c| c.is_ascii_digit()),
            Some(c) => joins(c),
            None => false,
        } && line.ends_with(joins);
        let mut last = before.chars().rev();
        let began = match last.next() {
            Some('.' | ',') => last.next().is_some_and(|c| c.is_ascii_digit()),
            Some(c) => joins(c),
            None => false,
        } && line.starts_with(joins);
        !goes_on && !began
    })
}

/// The same as [`SourceText::best`] for the sources a line cites together, each
/// with the passage closest to it.
pub(crate) fn say_together(texts: &[&SourceText], line: &str) -> Option<usize> {
    let line = crate::authorship::bare(line);
    let (words, numbers) = (words(&line), numbers(&line));
    let (mut said, mut counted) = (HashSet::new(), HashSet::new());
    for text in texts {
        let closest = text
            .passages
            .iter()
            .max_by_key(|(has, _)| words.intersection(has).count());
        if let Some((has, numbers)) = closest {
            said.extend(words.intersection(has));
            counted.extend(numbers.iter().cloned());
        }
    }
    (!said.is_empty() && said.len() * 2 >= words.len() && numbers.is_subset(&counted))
        .then_some(said.len())
}

/// Whether a line has a word to be found in other words, not only as it is.
pub(crate) fn has_words(line: &str) -> bool {
    !words(line).is_empty()
}

fn numbers(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_ascii_digit() && !matches!(c, '.' | ','))
        .map(|number| number.trim_matches(['.', ',']).replace(',', ""))
        .filter(|number| !number.is_empty())
        .collect()
}

fn words(text: &str) -> HashSet<String> {
    let words = crate::faithfulness::content_tokens(text);
    words.into_iter().collect()
}

fn one_line(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    words.join(" ").to_lowercase()
}

/// Note the lines of the page that `sources` say now. Call it in the
/// transaction that changes them, before their rows go.
pub(super) async fn note_lines_on(
    conn: &libsql::Connection,
    page_id: &str,
    sources: &[(String, String)],
) -> Result<(), WenlanError> {
    let mut rows = conn
        .query("SELECT content FROM pages WHERE id = ?1", [page_id])
        .await
        .map_err(sql)?;
    let Some(row) = rows.next().await.map_err(sql)? else {
        return Ok(());
    };
    let units = crate::authorship::sentence_units(&row.get::<String>(0).map_err(sql)?);
    drop(rows);
    let key = key(page_id);
    let noted: BTreeMap<String, usize> = metadata_json::load(conn, &key, sql)
        .await?
        .unwrap_or_default();
    // Only this page's own sources: one change can name many.
    let mut rows = conn
        .query(
            "WITH linked(id) AS (
                 SELECT dst_id FROM edges
                 WHERE src_kind = 'page' AND src_id = ?1 AND edge_type = 'cites'
                   AND valid_until IS NULL
                 UNION
                 SELECT listed.value
                 FROM pages p, json_each(COALESCE(p.source_memory_ids, '[]')) listed
                 WHERE p.id = ?1)
             SELECT source, source_id FROM memories WHERE source_id IN (SELECT id FROM linked)
             UNION
             SELECT source, source_id FROM memories WHERE id IN (SELECT id FROM linked)",
            [page_id],
        )
        .await
        .map_err(sql)?;
    let mut own: Vec<(String, String)> = Vec::new();
    while let Some(row) = rows.next().await.map_err(sql)? {
        own.push((row.get(0).map_err(sql)?, row.get(1).map_err(sql)?));
    }
    drop(rows);
    own.retain(|one| sources.contains(one));
    let mut texts = Vec::new();
    for (source, source_id) in &own {
        let mut rows = conn
            .query(
                "SELECT content FROM memories WHERE source = ?1 AND source_id = ?2
                 ORDER BY chunk_index",
                libsql::params![source.as_str(), source_id.as_str()],
            )
            .await
            .map_err(sql)?;
        let mut chunks = Vec::new();
        while let Some(row) = rows.next().await.map_err(sql)? {
            chunks.push(row.get::<String>(0).map_err(sql)?);
        }
        if !chunks.is_empty() {
            texts.push(SourceText::new(&chunks.join("\n\n")));
        }
    }
    let now: BTreeMap<String, usize> = units
        .into_iter()
        .filter_map(|unit| {
            let now = texts.iter().filter_map(|text| text.best(&unit.text)).max();
            let most = noted.get(&unit.hash).copied().max(now)?;
            Some((unit.hash, most))
        })
        .collect();
    if now != noted {
        metadata_json::save(conn, &key, &now, sql).await?;
    }
    Ok(())
}

/// Keep what was noted when a page gets a new id.
pub(super) async fn carry_on(
    conn: &libsql::Connection,
    old: &str,
    new: &str,
) -> Result<(), WenlanError> {
    conn.execute(
        "UPDATE OR IGNORE app_metadata SET key = ?2 WHERE key = ?1",
        libsql::params![key(old), key(new)],
    )
    .await
    .map_err(sql)?;
    Ok(())
}

impl MemoryDB {
    /// Fingerprints of the page's lines that a source said before it changed,
    /// each with how many of its words one passage had.
    pub(crate) async fn lines_sources_said(
        &self,
        page: &Page,
    ) -> Result<HashMap<String, usize>, WenlanError> {
        let conn = self.conn.lock().await;
        Ok(metadata_json::load(&conn, &key(&page.id), sql)
            .await?
            .unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::{say_together, SourceText};

    #[test]
    fn ux_ask_8_a_line_is_said_whole_and_with_its_numbers() {
        let source = SourceText::new("The fee is $120 a month.\n\nIt costs $1.50, by card.");
        for (line, said) in [
            ("The fee is $120.", true),
            ("The fee is $12.", false),
            ("- It costs $1.50", true),
            ("It costs $1.", false),
            ("The monthly fee is $90", false),
        ] {
            assert_eq!(source.says(line), said, "{line}");
        }
        let one = SourceText::new("Rules.\n\nMembers pay a $12 fee by card.");
        let two = SourceText::new("Orders ship within 30 days.");
        let line = "Members pay a $12 fee by card, and orders ship within 30 days [1][2].";
        assert!(!one.says(line) && !two.says(line));
        assert_eq!(say_together(&[&one, &two], line), Some(6));
        assert_eq!(say_together(&[&one, &two], &line.replace("30", "90")), None);
    }
}
