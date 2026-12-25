// SPDX-License-Identifier: Apache-2.0
//! Weighs a word match by how rare its words are.

use std::collections::{HashMap, HashSet};

use super::fts_query::stopwords;
use crate::error::WenlanError;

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
}

/// The query's words as quoted FTS5 terms, so no operator reaches `MATCH`.
/// Stopwords are left out unless the query has nothing else. A word with
/// punctuation inside (`v1.2`, `read-only`) stays one phrase.
fn query_terms(query: &str) -> Vec<String> {
    let words: Vec<String> = query
        .split_whitespace()
        .map(|word| {
            word.trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase()
        })
        .filter(|word| !word.is_empty())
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

/// Every row that holds a word of the query, best first.
pub(crate) async fn rows_by_word_rarity(
    conn: &libsql::Connection,
    query: &str,
) -> Result<Vec<WordHit>, WenlanError> {
    let failed = |e: libsql::Error| WenlanError::VectorDb(format!("word match: {e}"));
    let terms = query_terms(query);
    if terms.is_empty() {
        return Ok(Vec::new());
    }
    let mut rows = conn
        .query("SELECT count(*) FROM memories", ())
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
                "SELECT rowid, rank FROM memories_fts WHERE memories_fts MATCH ?1",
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
    Ok(rank_hits(total, &matches_by_word))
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
