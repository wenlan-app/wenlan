// SPDX-License-Identifier: Apache-2.0
//! Which source links a write keeps on a page, and which an earlier version
//! gives back. Only links are handled here: what a source says stays behind
//! the page's own Space, exactly as for a link the page never lost.
use super::{page_export, MemoryDB, UNFILED_SPACE_ID};
use crate::{read_scope::ReadScope, WenlanError};
use std::collections::HashSet;
use wenlan_types::pages::PageCitation;

/// The source links a page gets when one of its earlier versions is put back.
pub struct RestoredLinks {
    /// That version's sources in its order, then the ones the page has now.
    pub source_ids: Vec<String>,
    /// What each `[n]` of that version's text points to, not checked again.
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
        let citations = crate::citations::restored_citations(
            &earlier.content,
            recorded,
            &linked,
            &kinds,
            &source_ids,
        );
        Ok(Some(RestoredLinks {
            source_ids,
            citations,
        }))
    }
}
