// SPDX-License-Identifier: Apache-2.0
//! Weighs a word match by how rare its words are.

use std::collections::{HashMap, HashSet};

use super::fts_query::stopwords;
use crate::error::WenlanError;
use crate::quality_gate::is_cjk_char;

/// How gently memory search lets a match fade with its place in the word and
/// meaning lists (`1/(constant + place)`). At 60 the 1st place was worth only
/// 14% more than the 11th, so a slightly newer note that matched far worse
/// came first. Receipt: `REFERENCE.md`, "Place weight in memory search".
pub(crate) const MEMORY_RANK_CONSTANT: f32 = 10.0;

/// A row of `memories` that holds at least one of the query's words.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct WordHit {
    pub rowid: i64,
    /// Share of the query's word rarity the row holds: 1 with every word of a
    /// query that has a rare one, near 0 with only words that many rows have.
    pub share: f32,
    /// Raw FTS5 bm25 (negative, lower is better).
    pub bm25: f32,
    /// How many of the query's words the row holds.
    pub words: usize,
}

/// How many of the newest rows a search for a word written without spaces
/// reads. It reads text instead of the index, about 0.1 s for 10,000 rows, so
/// a very large library is not read whole while other calls wait.
const SCANNED_ROWS: usize = 30_000;

/// More pieces than this say nothing more about what a question is after.
const MAX_PIECES: usize = 64;

/// The query's words as quoted FTS5 terms, so no operator reaches `MATCH`.
/// Stopwords are left out unless the query has nothing else. A word with
/// punctuation inside (`v1.2`, `read-only`) stays one phrase. Words with
/// Chinese, Japanese or Korean in them are [`unspaced_words`].
fn query_terms(query: &str) -> Vec<String> {
    let words: Vec<String> = query
        .split_whitespace()
        .map(|word| {
            word.trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase()
        })
        .filter(|word| !word.is_empty() && !word.contains(is_cjk_char))
        .collect();
    let any_content = words
        .iter()
        .any(|word| !stopwords().contains(word.as_str()));
    let mut seen = HashSet::new();
    words
        .into_iter()
        .filter(|word| !any_content || !stopwords().contains(word.as_str()))
        .filter(|word| seen.insert(word.clone()))
        .map(|word| format!("\"{}\"", word.replace('"', "\"\"")))
        .collect()
}

/// The query's words in scripts written without spaces, each as the pieces to
/// look for. FTS5 indexes a whole run between two marks as one word, so a
/// search for 公寓 never found 找新公寓. A run is looked for two characters at
/// a time (公寓樓 as 公寓 and 寓樓), so a question still finds a note that says
/// the same in another order.
fn unspaced_words(query: &str) -> Vec<Vec<String>> {
    let mut seen = HashSet::new();
    let mut words = Vec::new();
    for word in query
        .split(|c: char| !c.is_alphanumeric() && !is_cjk_char(c))
        .filter(|word| word.contains(is_cjk_char))
    {
        let chars: Vec<char> = word.to_lowercase().chars().collect();
        // `Kralingen那間`: the two scripts are two words.
        for run in chars.chunk_by(|a, b| is_cjk_char(*a) == is_cjk_char(*b)) {
            let pieces: Vec<String> = if is_cjk_char(run[0]) && run.len() > 2 {
                run.windows(2).map(|pair| pair.iter().collect()).collect()
            } else {
                vec![run.iter().collect()]
            };
            let pieces: Vec<String> = pieces
                .into_iter()
                .filter(|piece| seen.len() < MAX_PIECES && seen.insert(piece.clone()))
                .collect();
            if !pieces.is_empty() {
                words.push(pieces);
            }
        }
    }
    words
}

/// The rows of `table` that hold each piece of `words`, newest rows first.
async fn rows_holding(
    conn: &libsql::Connection,
    table: SearchedTable,
    words: Vec<Vec<String>>,
) -> Result<Vec<Vec<(i64, f64)>>, libsql::Error> {
    let mut found: Vec<Vec<Vec<(i64, f64)>>> = words
        .iter()
        .map(|pieces| vec![Vec::new(); pieces.len()])
        .collect();
    let mut rows = conn
        .query(
            &format!(
                "SELECT rowid, {} FROM {} ORDER BY rowid DESC LIMIT {SCANNED_ROWS}",
                table.text(),
                table.name()
            ),
            (),
        )
        .await?;
    while let Some(row) = rows.next().await? {
        let rowid: i64 = row.get(0)?;
        let text = row.get::<String>(1).unwrap_or_default().to_lowercase();
        for (pieces, found) in words.iter().zip(&mut found) {
            for (piece, found) in pieces.iter().zip(found) {
                if text.contains(piece.as_str()) {
                    found.push((rowid, -1.0));
                }
            }
        }
    }
    // Two characters across the border of two words are often no word, so a
    // pair that is nowhere counts only when its whole run is nowhere.
    Ok(found
        .into_iter()
        .flat_map(|mut run| {
            if run.iter().any(|rows| !rows.is_empty()) {
                run.retain(|rows| !rows.is_empty());
            } else {
                run.truncate(1);
            }
            run
        })
        .collect())
}

/// What a word search looks through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SearchedTable {
    Memories,
    Pages,
}

impl SearchedTable {
    fn name(self) -> &'static str {
        match self {
            Self::Memories => "memories",
            Self::Pages => "pages",
        }
    }

    /// The columns its FTS5 index holds, as one text.
    fn text(self) -> &'static str {
        match self {
            Self::Memories => "coalesce(title, '') || ' ' || coalesce(content, '')",
            Self::Pages => {
                "coalesce(title, '') || ' ' || coalesce(summary, '') || ' ' || coalesce(content, '')"
            }
        }
    }
}

/// Scores rows from each query word's `(rowid, bm25)` matches in a library of
/// `total` rows. Best first: by share, then bm25.
fn rank_hits(total: i64, matches_by_word: &[Vec<(i64, f64)>]) -> Vec<WordHit> {
    let mut hits: HashMap<i64, WordHit> = HashMap::new();
    let mut whole = 0.0f32;
    for matches in matches_by_word {
        let rarity = ((total as f32 + 1.0) / (matches.len() as f32 + 1.0))
            .ln()
            .max(1e-6);
        whole += rarity;
        for &(rowid, bm25) in matches {
            let hit = hits.entry(rowid).or_default();
            hit.rowid = rowid;
            hit.share += rarity;
            hit.bm25 += bm25 as f32;
            hit.words += 1;
        }
    }
    // A query with only common words has little rarity in all. Measured against
    // itself, any match would look perfect, so it is measured against at least
    // the rarity of a word that a single row holds.
    whole = whole.max(((total as f32 + 1.0) / 2.0).ln());
    let mut hits: Vec<WordHit> = hits.into_values().collect();
    for hit in &mut hits {
        hit.share /= whole;
    }
    hits.sort_by(|a, b| {
        b.share
            .total_cmp(&a.share)
            .then(a.bm25.total_cmp(&b.bm25))
            .then(b.rowid.cmp(&a.rowid))
    });
    hits
}

/// Every memory that holds a word of the query, best first.
pub(crate) async fn rows_by_word_rarity(
    conn: &libsql::Connection,
    query: &str,
) -> Result<Vec<WordHit>, WenlanError> {
    Ok(word_hits(conn, SearchedTable::Memories, query).await?.0)
}

/// For a query with words written without spaces, the pages to join instead
/// of an FTS5 match: rowids as JSON, best first, those with every word and
/// then those with any. `None` leaves the query to FTS5.
pub(crate) async fn unspaced_page_rows(
    conn: &libsql::Connection,
    query: &str,
) -> Option<Vec<String>> {
    if !query.contains(is_cjk_char) || super::fts_query::fts_length_exceeded(query, 128) {
        return None;
    }
    let (hits, words) = word_hits(conn, SearchedTable::Pages, query)
        .await
        .map_err(|e| log::warn!("[memory_db] page word search failed: {e}"))
        .ok()?;
    let rowids = |every: bool| {
        let rowids: Vec<i64> = hits
            .iter()
            .filter(|hit| !every || hit.words == words)
            .map(|hit| hit.rowid)
            .collect();
        serde_json::json!(rowids).to_string()
    };
    Some(vec![rowids(true), rowids(false)])
}

/// The rows of `table` that hold a word of the query, best first, and how many
/// words were looked for.
async fn word_hits(
    conn: &libsql::Connection,
    table: SearchedTable,
    query: &str,
) -> Result<(Vec<WordHit>, usize), WenlanError> {
    let failed = |e: libsql::Error| WenlanError::VectorDb(format!("word match: {e}"));
    let terms = query_terms(query);
    let unspaced = unspaced_words(query);
    if terms.is_empty() && unspaced.is_empty() {
        return Ok((Vec::new(), 0));
    }
    let name = table.name();
    let mut rows = conn
        .query(&format!("SELECT count(*) FROM {name}"), ())
        .await
        .map_err(failed)?;
    let total: i64 = match rows.next().await.map_err(failed)? {
        Some(row) => row.get(0).map_err(failed)?,
        None => 0,
    };
    let mut matches_by_word = Vec::with_capacity(terms.len());
    for term in terms {
        let mut rows = conn
            .query(
                &format!("SELECT rowid, rank FROM {name}_fts WHERE {name}_fts MATCH ?1"),
                libsql::params![term],
            )
            .await
            .map_err(failed)?;
        let mut matches: Vec<(i64, f64)> = Vec::new();
        while let Some(row) = rows.next().await.map_err(failed)? {
            matches.push((row.get(0).map_err(failed)?, row.get(1).map_err(failed)?));
        }
        matches_by_word.push(matches);
    }
    if !unspaced.is_empty() {
        matches_by_word.extend(rows_holding(conn, table, unspaced).await.map_err(failed)?);
    }
    Ok((rank_hits(total, &matches_by_word), matches_by_word.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terms_drop_stopwords_and_quote_punctuation() {
        assert_eq!(
            query_terms("What is the read-only port, PORT?"),
            ["\"read-only\"", "\"port\""]
        );
        assert_eq!(
            query_terms("what is the"),
            ["\"what\"", "\"is\"", "\"the\""]
        );
        assert!(query_terms(" ?! \" ").is_empty());
    }

    #[test]
    fn words_without_spaces_are_looked_for_two_characters_at_a_time() {
        let words = |query| unspaced_words(query);
        assert_eq!(words("公寓 電梯"), [["公寓"], ["電梯"]]);
        assert_eq!(words("找新公寓？"), [["找新", "新公", "公寓"]]);
        assert_eq!(
            words("Kralingen那間 lift"),
            [vec!["kralingen"], vec!["那間"]]
        );
        assert_eq!(query_terms("Kralingen那間 lift"), ["\"lift\""]);
        assert_eq!(words("燈"), [["燈"]]);
        assert!(words("the lift").is_empty());
        assert!(words(&"一二三四五六七八九十百千".repeat(40))[0].len() <= MAX_PIECES);
    }

    #[test]
    fn one_rare_word_beats_two_common_ones() {
        let common: Vec<(i64, f64)> = (1..=60).map(|rowid| (rowid, -1.0)).collect();
        let hits = rank_hits(100, &[common.clone(), common, vec![(99, -4.0)]]);
        assert_eq!(hits.len(), 61);
        assert_eq!(hits[0].rowid, 99);
        assert!(hits[0].share > 0.7 && hits[1].share < 0.3);
    }

    #[test]
    fn a_query_of_only_common_words_weighs_little() {
        let garden: Vec<(i64, f64)> = (1..=3_000).map(|rowid| (rowid, -1.0)).collect();
        assert!(rank_hits(9_000, &[garden])[0].share < 0.2);
        assert!(rank_hits(9_000, &[vec![(1, -9.0)]])[0].share > 0.99);
    }

    #[test]
    fn every_word_is_the_whole_share_and_bm25_breaks_ties() {
        let hits = rank_hits(9, &[vec![(1, -1.0), (2, -2.0)], vec![(1, -1.0), (2, -2.0)]]);
        assert_eq!(hits[0].rowid, 2);
        assert!(hits.iter().all(|hit| (hit.share - 1.0).abs() < 1e-5));
        assert!(rank_hits(0, &[vec![]]).is_empty());
    }
}
