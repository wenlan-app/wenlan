// SPDX-License-Identifier: Apache-2.0
//! The whole text of memories too long for one stored part, and which sources
//! of a page were forgotten. An update that sees half a source takes what the
//! other half says for unsupported (UX-ASK-8).

use super::{MemoryDB, WenlanError};

/// Give each memory in `found` that is stored in several parts all of them.
/// Folder documents are whole already.
pub(super) async fn fill(
    conn: &libsql::Connection,
    found: &mut [(String, String)],
) -> Result<(), WenlanError> {
    let err = |e: libsql::Error| WenlanError::VectorDb(format!("whole memory texts: {e}"));
    for (id, text) in found {
        let mut rows = conn
            .query(
                &format!(
                    "SELECT content, authored_content FROM memories
                  WHERE source_id = ?1 AND source = 'memory'
                    AND COALESCE(source_agent, '') <> 'folder'
                    AND {}
                  ORDER BY chunk_index",
                    super::not_self_archived("memories")
                ),
                libsql::params![id.as_str()],
            )
            .await
            .map_err(err)?;
        let (mut parts, mut authored): (Vec<String>, Option<String>) = (Vec::new(), None);
        while let Some(row) = rows.next().await.map_err(err)? {
            parts.push(row.get(0).map_err(err)?);
            authored = authored.or(row.get(1).map_err(err)?);
        }
        if parts.len() > 1 {
            *text = authored.unwrap_or_else(|| parts.join("\n"));
        }
    }
    Ok(())
}

impl MemoryDB {
    /// The memories among `ids` that were forgotten at or after `since`.
    pub(crate) async fn forgotten_since(
        &self,
        ids: &[String],
        since: i64,
    ) -> Result<Vec<String>, WenlanError> {
        let err = |e: libsql::Error| WenlanError::VectorDb(format!("forgotten sources: {e}"));
        let ids_json = serde_json::to_string(ids)?;
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT DISTINCT m.source_id FROM memories m
                  WHERE m.source = 'memory' AND m.supersede_mode = 'evicted'
                    AND m.source_id IN (SELECT value FROM json_each(?1))
                    AND json_valid(m.changelog)
                    AND json_extract(m.changelog, '$[#-1].at') >= ?2
                  ORDER BY m.source_id",
                libsql::params![ids_json, since],
            )
            .await
            .map_err(err)?;
        let mut gone = Vec::new();
        while let Some(row) = rows.next().await.map_err(err)? {
            gone.push(row.get(0).map_err(err)?);
        }
        Ok(gone)
    }
}
