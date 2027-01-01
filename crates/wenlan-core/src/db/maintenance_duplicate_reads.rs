// SPDX-License-Identifier: Apache-2.0

use super::MemoryDB;
use crate::error::WenlanError;

#[derive(Debug)]
pub(crate) struct NearDuplicatePairRead {
    pub(crate) left_id: String,
    pub(crate) right_id: String,
    pub(crate) left_embedding: Vec<f32>,
    pub(crate) right_embedding: Vec<f32>,
    pub(crate) left_fallback_sources: Vec<String>,
    pub(crate) right_fallback_sources: Vec<String>,
    pub(crate) left_sources_valid: bool,
    pub(crate) right_sources_valid: bool,
    pub(crate) eligible: bool,
}

pub(crate) struct NearDuplicateSliceReader<'db> {
    conn: DuplicateConnection<'db>,
}

enum DuplicateConnection<'a> {
    Locked(tokio::sync::MutexGuard<'a, libsql::Connection>),
    Borrowed(&'a libsql::Connection),
}

impl std::ops::Deref for DuplicateConnection<'_> {
    type Target = libsql::Connection;
    fn deref(&self) -> &Self::Target {
        match self {
            Self::Locked(conn) => conn,
            Self::Borrowed(conn) => conn,
        }
    }
}

impl MemoryDB {
    pub(crate) async fn begin_near_duplicate_slice_reader(&self) -> NearDuplicateSliceReader<'_> {
        NearDuplicateSliceReader {
            conn: DuplicateConnection::Locked(self.conn.lock().await),
        }
    }
}

impl NearDuplicateSliceReader<'_> {
    pub(crate) fn on_connection(conn: &libsql::Connection) -> NearDuplicateSliceReader<'_> {
        NearDuplicateSliceReader {
            conn: DuplicateConnection::Borrowed(conn),
        }
    }

    pub(crate) async fn scan_near_duplicate_slice(
        &self,
        cursor: Option<(&str, &str)>,
        pair_read_limit: usize,
    ) -> Result<Vec<NearDuplicatePairRead>, WenlanError> {
        self.read_pairs(cursor, pair_read_limit, None).await
    }

    pub(crate) async fn read_pair(
        &self,
        left: &str,
        right: &str,
    ) -> Result<Vec<NearDuplicatePairRead>, WenlanError> {
        let (left, right) = if left < right {
            (left, right)
        } else {
            (right, left)
        };
        self.read_pairs(None, 1, Some((left, right))).await
    }

    async fn read_pairs(
        &self,
        cursor: Option<(&str, &str)>,
        pair_read_limit: usize,
        pair: Option<(&str, &str)>,
    ) -> Result<Vec<NearDuplicatePairRead>, WenlanError> {
        let mut sql = String::from(
            "SELECT a.id, b.id, a.embedding, b.embedding, \
                    a.source_memory_ids, b.source_memory_ids, \
                    CASE WHEN a.status = 'active' \
                               AND b.status = 'active' \
                               AND COALESCE(a.creation_kind, 'distilled') <> 'source' \
                               AND COALESCE(b.creation_kind, 'distilled') <> 'source' \
                               AND COALESCE(a.kind, 'concept') <> 'entity' \
                               AND COALESCE(b.kind, 'concept') <> 'entity' \
                               AND COALESCE(a.workspace, a.space, '') = COALESCE(b.workspace, b.space, '') \
                               AND lower(a.title) != 'overview' \
                               AND lower(b.title) != 'overview' \
                         THEN 1 ELSE 0 END AS eligible \
             FROM pages a \
             JOIN pages b ON a.id < b.id \
             WHERE 1 = 1",
        );
        let mut bind = Vec::<libsql::Value>::new();
        if let Some((left, right)) = pair {
            sql.push_str(" AND a.id = ? AND b.id = ?");
            bind.push(libsql::Value::Text(left.to_owned()));
            bind.push(libsql::Value::Text(right.to_owned()));
        }
        if let Some((left_id, right_id)) = cursor {
            sql.push_str(" AND (a.id > ? OR (a.id = ? AND b.id > ?))");
            bind.push(libsql::Value::Text(left_id.to_owned()));
            bind.push(libsql::Value::Text(left_id.to_owned()));
            bind.push(libsql::Value::Text(right_id.to_owned()));
        }
        sql.push_str(" ORDER BY a.id, b.id LIMIT ?");
        bind.push(libsql::Value::Integer(pair_read_limit as i64));

        let mut rows = self
            .conn
            .query(&sql, libsql::params_from_iter(bind))
            .await
            .map_err(|error| WenlanError::VectorDb(format!("bounded Page pair scan: {error}")))?;
        let mut pair_rows = Vec::new();
        while let Some(row) = rows
            .next()
            .await
            .map_err(|error| WenlanError::VectorDb(format!("bounded Page pair row: {error}")))?
        {
            let decode_embedding = |index| {
                row.get::<Vec<u8>>(index)
                    .unwrap_or_default()
                    .chunks_exact(4)
                    .map(|bytes| f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
                    .collect::<Vec<_>>()
            };
            let decode_sources = |index| {
                row.get::<String>(index)
                    .ok()
                    .and_then(|json| serde_json::from_str::<Vec<String>>(&json).ok())
            };
            let left_sources = decode_sources(4);
            let right_sources = decode_sources(5);
            pair_rows.push(NearDuplicatePairRead {
                left_id: row
                    .get::<String>(0)
                    .map_err(|e| WenlanError::VectorDb(e.to_string()))?,
                right_id: row
                    .get::<String>(1)
                    .map_err(|e| WenlanError::VectorDb(e.to_string()))?,
                left_embedding: decode_embedding(2),
                right_embedding: decode_embedding(3),
                left_sources_valid: left_sources.is_some(),
                right_sources_valid: right_sources.is_some(),
                left_fallback_sources: left_sources.unwrap_or_default(),
                right_fallback_sources: right_sources.unwrap_or_default(),
                eligible: row
                    .get::<i64>(6)
                    .map_err(|e| WenlanError::VectorDb(e.to_string()))?
                    != 0,
            });
        }
        drop(rows);

        Ok(pair_rows)
    }

    /// G6 Stage 1.3: reads `edges` (`cites`, `dst_kind='memory'`) instead of
    /// `page_sources`. Orders by id, not `linked_at` -- no ordering-trap concern.
    pub(crate) async fn load_bounded_page_source_ids(
        &self,
        page_id: &str,
        source_read_limit: usize,
    ) -> Result<Vec<String>, WenlanError> {
        let mut source_rows = self
            .conn
            .query(
                "SELECT dst_id FROM edges \
                 WHERE edge_type = 'cites' AND valid_until IS NULL AND dst_kind = 'memory' \
                       AND src_kind = 'page' AND src_id = ?1 \
                 ORDER BY dst_id LIMIT ?2",
                libsql::params![page_id, source_read_limit as i64],
            )
            .await
            .map_err(|error| {
                WenlanError::VectorDb(format!("bounded Page sources for '{page_id}': {error}"))
            })?;
        let mut source_ids = Vec::new();
        while let Some(row) = source_rows.next().await.map_err(|error| {
            WenlanError::VectorDb(format!("bounded Page source row for '{page_id}': {error}"))
        })? {
            source_ids.push(
                row.get::<String>(0)
                    .map_err(|e| WenlanError::VectorDb(e.to_string()))?,
            );
        }
        Ok(source_ids)
    }
}
