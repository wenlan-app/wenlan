// SPDX-License-Identifier: Apache-2.0
//! Which source links a write keeps on a page, and which an earlier version
//! gives back. Only links are handled here: what a source says stays behind
//! the page's own Space, exactly as for a link the page never lost.
use super::{page_export, MemoryDB, UNFILED_SPACE_ID};
use crate::{read_scope::ReadScope, WenlanError};
use std::collections::{HashMap, HashSet};
use wenlan_types::pages::PageCitation;

/// The source links a page gets when one of its earlier versions is put back.
pub struct RestoredLinks {
    /// That version's sources in its order, then the ones the page has now.
    pub source_ids: Vec<String>,
    /// What each `[n]` of that version's text points to, with its check where
    /// the source still says the same.
    /// `None` when the text's numbers cannot be told apart from plain text.
    pub citations: Option<Vec<PageCitation>>,
}

fn sql(error: libsql::Error) -> WenlanError {
    WenlanError::VectorDb(format!("page source links: {error}"))
}

/// Whether the source `id` names (an SQL expression) is still saved.
fn is_saved(id: &str) -> String {
    let live = super::page_source_chunk_is_live("m");
    format!(
        "(EXISTS (SELECT 1 FROM memories m WHERE (m.source_id = {id} OR m.id = {id})
              AND m.source != 'episode' AND {live})
          OR EXISTS (SELECT 1 FROM pages saved WHERE saved.id = {id} AND saved.status = 'active'))"
    )
}

/// The web links in a page's text, each once and in order: Markdown links and
/// bare addresses. Links inside code are not the page's own.
fn web_links(content: &str) -> Vec<String> {
    use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd, TextMergeStream};
    let mut links: Vec<String> = Vec::new();
    let mut add = |link: &str| {
        let is_web = link.starts_with("https://") || link.starts_with("http://");
        if is_web && !links.iter().any(|seen| seen == link) {
            links.push(link.to_string());
        }
    };
    let mut in_code = false;
    let options = Options::ENABLE_TABLES | Options::ENABLE_FOOTNOTES;
    for event in TextMergeStream::new(Parser::new_ext(content, options)) {
        match event {
            Event::Start(Tag::CodeBlock(_)) => in_code = true,
            Event::End(TagEnd::CodeBlock) => in_code = false,
            Event::Start(Tag::Link { dest_url, .. }) => add(&dest_url),
            Event::Text(text) if !in_code => {
                let mut rest = text.as_ref();
                while let Some(at) = rest.find("http") {
                    rest = &rest[at..];
                    // `[` ends an address too: "https://a.example/x[1]" is cited.
                    let end = rest
                        .find(|c: char| {
                            c.is_whitespace()
                                || "<>[]\"“”‘’，。、；：！？「」『』（）《》【】".contains(c)
                        })
                        .unwrap_or(rest.len());
                    let mut link =
                        rest[..end].trim_end_matches(['.', ',', ';', ':', '!', '?', '\'']);
                    // "(see https://a.example/x)": the bracket is the sentence's.
                    while link.ends_with(')')
                        && link.matches(')').count() > link.matches('(').count()
                    {
                        link = &link[..link.len() - 1];
                    }
                    let web = link.starts_with("https://") || link.starts_with("http://");
                    add(link);
                    // An address inside another one is not a link of its own.
                    rest = &rest[if web { end } else { "http".len() }..];
                }
            }
            _ => {}
        }
    }
    links
}

/// The ways one web address may have been written down when its source was
/// saved: as it is here, without the place in the page it points to, with or
/// without a closing slash, and with its non-English letters escaped or not.
fn link_spellings(link: &str) -> Vec<String> {
    let mut forms = vec![link.to_string()];
    // "#section" is a place in the page; "#inbox/abc" names a page of its own.
    if let Some((page, place)) = link.split_once('#') {
        if !place.contains('/') {
            forms.push(page.to_string());
        }
    }
    for form in forms.clone() {
        if !form.contains(['#', '?']) {
            forms.push(match form.strip_suffix('/') {
                Some(bare) => bare.to_string(),
                None => format!("{form}/"),
            });
        }
    }
    let mut seen = HashSet::new();
    forms
        .into_iter()
        .flat_map(|form| {
            let plain = crate::sources::logseq::percent_decode(&form);
            let escaped = reqwest::Url::parse(&form).map(String::from).ok();
            [Some(form), Some(plain), escaped]
        })
        .flatten()
        .filter(|spelling| seen.insert(spelling.clone()))
        .collect()
}

const ONCE_LINKED: &str =
    "SELECT linked.value FROM page_history h, json_each(h.source_memory_ids) linked
     WHERE h.page_id = ?1";

/// Refuse, in the write's own transaction, to link again a source the page
/// once had and that was deleted or forgotten after the write checked it. A
/// write whose page has moved on is left to its own version check, which knows
/// how to answer it.
pub(super) async fn refuse_gone_sources(
    conn: &libsql::Connection,
    page_id: &str,
    source_ids: &[&str],
    expected_version: Option<i64>,
    expected_source_revision: Option<i64>,
) -> Result<(), WenlanError> {
    let gone = column(
        conn,
        &format!(
            "SELECT wanted.value FROM json_each(?2) wanted
             WHERE wanted.value NOT IN (
                 SELECT own.value FROM pages p, json_each(p.source_memory_ids) own WHERE p.id = ?1)
               AND wanted.value IN ({ONCE_LINKED})
               AND EXISTS (SELECT 1 FROM pages p WHERE p.id = ?1
                 AND (?3 IS NULL OR p.version = ?3)
                 AND (?4 IS NULL OR COALESCE(p.source_revision, 0) = ?4))
               AND NOT {}",
            is_saved("wanted.value")
        ),
        libsql::params![
            page_id,
            serde_json::to_string(source_ids)?,
            expected_version,
            expected_source_revision
        ],
    )
    .await?;
    if gone.is_empty() {
        return Ok(());
    }
    Err(WenlanError::Conflict(
        "source_read_refused: a source this page once had is no longer saved; reread the page and retry"
            .into(),
    ))
}

async fn column(
    conn: &libsql::Connection,
    query: &str,
    params: impl libsql::params::IntoParams,
) -> Result<Vec<String>, WenlanError> {
    let mut rows = conn.query(query, params).await.map_err(sql)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(sql)? {
        out.push(row.get(0).map_err(sql)?);
    }
    Ok(out)
}

impl MemoryDB {
    /// The ids the page's own Space holds nothing for. One in another Space
    /// and one that is gone read the same.
    pub async fn sources_outside_space(
        &self,
        ids: &[String],
        page_scope: &ReadScope,
    ) -> Result<Vec<String>, WenlanError> {
        let space = match page_scope {
            ReadScope::Space(space) => space.as_str(),
            ReadScope::Uncategorized => UNFILED_SPACE_ID,
            ReadScope::Global => return Ok(Vec::new()),
        };
        let conn = self.conn.lock().await;
        column(
            &conn,
            "SELECT value FROM json_each(?1) WHERE NOT EXISTS (
                 SELECT 1 FROM memories m WHERE (m.source_id = value OR m.id = value)
                   AND COALESCE(m.space, ?3) = ?2)
             ORDER BY key",
            libsql::params![serde_json::to_string(ids)?, space, UNFILED_SPACE_ID],
        )
        .await
    }

    /// The saved sources a page's text links to that `source_ids` leaves out,
    /// as (id, title) in the order the text links them. Only sources the
    /// page's own Space can read are named.
    pub async fn linked_sources_left_out(
        &self,
        content: &str,
        source_ids: &[String],
        page_scope: &ReadScope,
    ) -> Result<Vec<(String, String)>, WenlanError> {
        let mut left_out: Vec<(String, String)> = Vec::new();
        for link in web_links(content) {
            let spellings = link_spellings(&link);
            if spellings.iter().any(|id| source_ids.contains(id)) {
                continue;
            }
            let saved = match self.citation_source_metadata(&spellings, page_scope).await {
                Ok(saved) => saved,
                // One source that cannot be read must not hide the others.
                Err(WenlanError::Validation(_)) => continue,
                Err(error) => return Err(error),
            };
            if let Some(item) = saved.into_iter().next() {
                if !left_out.iter().any(|(id, _)| *id == item.source_id) {
                    left_out.push((item.source_id, item.title));
                }
            }
        }
        Ok(left_out)
    }

    /// The other Spaces that hold any part of one of `ids`, by id.
    pub(crate) async fn other_spaces_of_sources(
        &self,
        ids: &[String],
        page_scope: &ReadScope,
    ) -> Result<Vec<(String, Option<String>)>, WenlanError> {
        let Some(space) = page_scope.stored_space() else {
            return Ok(Vec::new());
        };
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT DISTINCT value, m.space FROM json_each(?1)
                 JOIN memories m ON m.source_id = value OR m.id = value
                 WHERE COALESCE(m.space, ?3) <> ?2",
                libsql::params![serde_json::to_string(ids)?, space, UNFILED_SPACE_ID],
            )
            .await
            .map_err(sql)?;
        let mut out = Vec::new();
        while let Some(row) = rows.next().await.map_err(sql)? {
            out.push((row.get(0).map_err(sql)?, row.get(1).map_err(sql)?));
        }
        Ok(out)
    }

    /// Those of `ids` that an earlier version of the page linked and that are
    /// still saved, in any Space. A deleted or forgotten source is not one.
    pub async fn earlier_page_sources(
        &self,
        page_id: &str,
        ids: &[String],
    ) -> Result<Vec<String>, WenlanError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let conn = self.conn.lock().await;
        column(
            &conn,
            &format!(
                "SELECT wanted.value FROM json_each(?2) wanted
                 WHERE wanted.value IN ({ONCE_LINKED}) AND {}
                 ORDER BY wanted.key",
                is_saved("wanted.value")
            ),
            libsql::params![page_id, serde_json::to_string(ids)?],
        )
        .await
    }

    /// The links to put back with `version` of the page. No link the page has
    /// now is taken off: a source can join a page without a new version, so
    /// the earlier list alone could lose one.
    pub async fn restored_page_links(
        &self,
        page_id: &str,
        version: i64,
        current: &[String],
    ) -> Result<Option<RestoredLinks>, WenlanError> {
        let Some(earlier) = self.get_page_history_at(page_id, version).await? else {
            return Ok(None);
        };
        let linked = earlier.source_memory_ids;
        let saved: HashSet<String> = self
            .earlier_page_sources(page_id, &linked)
            .await?
            .into_iter()
            .chain(current.iter().cloned())
            .collect();
        let mut seen = HashSet::new();
        let source_ids: Vec<String> = linked
            .iter()
            .filter(|id| saved.contains(*id))
            .chain(current)
            .filter(|id| seen.insert(id.as_str()))
            .cloned()
            .collect();
        let recorded = {
            let conn = self.conn.lock().await;
            page_export::saved_citations_on(&conn, page_id, version, &earlier.content).await?
        };
        let kinds = self.resolve_source_kinds(&linked).await?;
        // A source that still says what was checked keeps the check, so a
        // weak one comes back marked. One a newer memory replaced backs
        // nothing any more, whatever it says.
        let replaced = self
            .replaced_sources(&source_ids, &ReadScope::Global)
            .await?;
        let mut digests = HashMap::new();
        for id in source_ids.iter().filter(|id| !replaced.contains(*id)) {
            if let Some((_, text)) = self.cited_source_state(id).await? {
                let digest = super::sentence_history::cited_text_digest(&text);
                digests.insert(id.clone(), digest);
            }
        }
        let citations = crate::citations::restored_citations(
            &earlier.content,
            recorded,
            &linked,
            &kinds,
            &source_ids,
            &digests,
        );
        Ok(Some(RestoredLinks {
            source_ids,
            citations,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_links_reads_markdown_links_and_bare_addresses_but_not_code() {
        let content = "見[原文](https://zh.example.org/林登州集_(四庫全書本)/卷07)，\
            另見https://b.example/x。(also https://c.example/y_(z)).\n\n\
            | 用在 | 條款 |\n|---|---|\n| 水 | [頁](https://d.example/) |\n\n\
            `https://code.example/a`\n\n```\nhttps://code.example/b\n```\n\n\
            [again](https://b.example/x) [page](other.md) <https://e.example/q?a=1&b=2> \
            “https://f.example/z” https://g.example/w[1] \
            https://web.example/2024/https://h.example/old";
        assert_eq!(
            web_links(content),
            [
                "https://zh.example.org/林登州集_(四庫全書本)/卷07",
                "https://b.example/x",
                "https://c.example/y_(z)",
                "https://d.example/",
                "https://e.example/q?a=1&b=2",
                "https://f.example/z",
                "https://g.example/w",
                "https://web.example/2024/https://h.example/old",
            ]
        );
    }

    #[test]
    fn link_spellings_cover_the_ways_one_address_is_written() {
        let plain = "https://zh.example.org/漢江";
        let escaped = "https://zh.example.org/%E6%BC%A2%E6%B1%9F";
        assert!(link_spellings(plain).contains(&escaped.to_string()));
        assert!(link_spellings(escaped).contains(&plain.to_string()));
        let page = "https://a.example/doc".to_string();
        assert!(link_spellings("https://a.example/doc#part-2").contains(&page));
        assert!(link_spellings("https://a.example/doc/").contains(&page));
        assert!(!link_spellings("https://a.example/doc#inbox/9").contains(&page));
    }
}
