// SPDX-License-Identifier: Apache-2.0
//! Bounded presence probes over the `refinement_queue` table.

use super::MemoryDB;
use crate::error::WenlanError;

async fn cleanup_reason_on(
    conn: &libsql::Connection,
    action: &str,
    ids: &[String],
    threshold: Option<f64>,
) -> Result<Option<bool>, WenlanError> {
    if action == "page_merge" {
        let Some(threshold) = threshold else {
            return Ok(None);
        };
        let (Some(left), Some(right)) = (ids.first(), ids.get(1)) else {
            return Ok(None);
        };
        let reader = super::NearDuplicateSliceReader::on_connection(conn);
        return crate::maintenance::page_pair_still_matches(&reader, left, right, threshold).await;
    }
    let Some(id) = ids.first() else {
        return Ok(None);
    };
    let mut rows = conn.query(
        "SELECT status, COALESCE(creation_kind, 'distilled'), COALESCE(user_edited, 0), source_memory_ids FROM pages WHERE id = ?1",
        libsql::params![id.as_str()],
    ).await.map_err(|e| WenlanError::VectorDb(format!("cleanup page: {e}")))?;
    let Some(row) = rows
        .next()
        .await
        .map_err(|e| WenlanError::VectorDb(e.to_string()))?
    else {
        return Ok(Some(false));
    };
    let status: String = row
        .get(0)
        .map_err(|e| WenlanError::VectorDb(e.to_string()))?;
    let creation_kind: String = row
        .get(1)
        .map_err(|e| WenlanError::VectorDb(e.to_string()))?;
    let edited: i64 = row
        .get(2)
        .map_err(|e| WenlanError::VectorDb(e.to_string()))?;
    let fallback: Option<String> = row
        .get(3)
        .map_err(|e| WenlanError::VectorDb(e.to_string()))?;
    drop(rows);
    if status != "active" || creation_kind == "authored" || edited != 0 {
        return Ok(Some(false));
    }
    let reader = super::NearDuplicateSliceReader::on_connection(conn);
    let sources = reader
        .load_bounded_page_source_ids(id, crate::maintenance::STUB_PAGE_SOURCE_FLOOR)
        .await?;
    let count = if sources.is_empty() {
        match fallback.and_then(|json| serde_json::from_str::<Vec<String>>(&json).ok()) {
            Some(ids) => ids.len(),
            None => return Ok(None),
        }
    } else {
        sources.len()
    };
    Ok(Some(count < crate::maintenance::STUB_PAGE_SOURCE_FLOOR))
}

impl MemoryDB {
    pub(super) async fn cleanup_card_outdated_on(
        conn: &libsql::Connection,
        id: &str,
        action: &str,
        ids: &[String],
    ) -> Result<bool, WenlanError> {
        let mut rows = conn.query("SELECT source_ids, payload FROM refinement_queue WHERE id = ?1 AND action = ?2 AND status IN ('pending', 'awaiting_review')", libsql::params![id, action]).await.map_err(|e| WenlanError::VectorDb(e.to_string()))?;
        let Some(row) = rows
            .next()
            .await
            .map_err(|e| WenlanError::VectorDb(e.to_string()))?
        else {
            return Err(WenlanError::Validation(
                "This review card is already closed.".into(),
            ));
        };
        let raw: String = row
            .get(0)
            .map_err(|e| WenlanError::VectorDb(e.to_string()))?;
        let payload: Option<String> = row
            .get(1)
            .map_err(|e| WenlanError::VectorDb(e.to_string()))?;
        drop(rows);
        if serde_json::from_str::<Vec<String>>(&raw).ok().as_deref() != Some(ids) {
            return Err(WenlanError::Conflict(
                "This review card changed while it was being accepted.".into(),
            ));
        }
        let fallback_threshold = payload
            .as_deref()
            .and_then(|p| serde_json::from_str::<serde_json::Value>(p).ok())
            .and_then(|p| p.get("page_match_threshold").and_then(|v| v.as_f64()));
        let mut rows = conn
            .query(
                "SELECT value FROM app_metadata WHERE key = 'cleanup_page_match_threshold'",
                (),
            )
            .await
            .map_err(|e| WenlanError::VectorDb(e.to_string()))?;
        let threshold = match rows
            .next()
            .await
            .map_err(|e| WenlanError::VectorDb(e.to_string()))?
        {
            Some(row) => row
                .get::<String>(0)
                .map_err(|e| WenlanError::VectorDb(e.to_string()))?
                .parse::<f64>()
                .ok(),
            None => None,
        }
        .or(fallback_threshold);
        drop(rows);
        Ok(matches!(
            cleanup_reason_on(conn, action, ids, threshold).await?,
            Some(false)
        ))
    }

    pub(super) async fn supersede_cleanup_card_on(
        conn: &libsql::Connection,
        id: &str,
    ) -> Result<(), WenlanError> {
        let changed = conn.execute("UPDATE refinement_queue SET status = 'superseded', resolved_at = datetime('now') WHERE id = ?1 AND status IN ('pending', 'awaiting_review')", libsql::params![id]).await.map_err(|e| WenlanError::VectorDb(e.to_string()))?;
        if changed != 1 {
            return Err(WenlanError::Conflict(
                "This review card has already closed.".into(),
            ));
        }
        Ok(())
    }

    pub(crate) async fn recheck_cleanup_card(&self, threshold: f64) -> Result<(), WenlanError> {
        let conn = self.conn.lock().await;
        let mut rows = conn.query(
            "SELECT rowid, id, action, source_ids FROM refinement_queue \
             WHERE status IN ('pending', 'awaiting_review') AND action IN ('page_merge', 'page_keep_or_archive') \
             ORDER BY CASE WHEN rowid > COALESCE((SELECT CAST(value AS INTEGER) FROM app_metadata WHERE key = 'cleanup_review_cursor'), 0) THEN 0 ELSE 1 END, rowid LIMIT 1",
            (),
        ).await.map_err(|e| WenlanError::VectorDb(e.to_string()))?;
        let Some(row) = rows
            .next()
            .await
            .map_err(|e| WenlanError::VectorDb(e.to_string()))?
        else {
            return Ok(());
        };
        let cursor: i64 = row
            .get(0)
            .map_err(|e| WenlanError::VectorDb(e.to_string()))?;
        let id: String = row
            .get(1)
            .map_err(|e| WenlanError::VectorDb(e.to_string()))?;
        let action: String = row
            .get(2)
            .map_err(|e| WenlanError::VectorDb(e.to_string()))?;
        let source_ids: String = row
            .get(3)
            .map_err(|e| WenlanError::VectorDb(e.to_string()))?;
        drop(rows);
        conn.execute("BEGIN", ())
            .await
            .map_err(|e| WenlanError::VectorDb(e.to_string()))?;
        let result: Result<(), WenlanError> = async {
            conn.execute("INSERT INTO app_metadata (key, value) VALUES ('cleanup_review_cursor', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value", libsql::params![cursor.to_string()]).await.map_err(|e| WenlanError::VectorDb(e.to_string()))?;
            if let Ok(ids) = serde_json::from_str::<Vec<String>>(&source_ids) {
                if matches!(cleanup_reason_on(&conn, &action, &ids, Some(threshold)).await, Ok(Some(false))) {
                    conn.execute("UPDATE refinement_queue SET status = 'superseded', resolved_at = datetime('now') WHERE id = ?1 AND action = ?2 AND source_ids = ?3 AND status IN ('pending', 'awaiting_review')", libsql::params![id, action, source_ids]).await.map_err(|e| WenlanError::VectorDb(e.to_string()))?;
                }
            }
            Ok(())
        }.await;
        match result {
            Ok(()) => super::commit_or_rollback(&conn)
                .await
                .map(|_| ())
                .map_err(|e| WenlanError::VectorDb(e.to_string())),
            Err(e) => {
                let _ = conn.execute("ROLLBACK", ()).await;
                Err(e)
            }
        }
    }

    pub(crate) async fn put_cleanup_review(
        &self,
        id: &str,
        action: &str,
        source_ids: &[String],
        payload: &str,
        confidence: f64,
    ) -> Result<bool, WenlanError> {
        let source_ids = serde_json::to_string(source_ids)?;
        let conn = self.conn.lock().await;
        let changed = conn
            .execute(
                "INSERT INTO refinement_queue (id, action, source_ids, payload, confidence, status) \
                 SELECT ?1, ?2, ?3, ?4, ?5, 'awaiting_review' \
                 WHERE (SELECT count(*) FROM refinement_queue WHERE status IN ('pending', 'awaiting_review') AND action IN ('page_merge', 'page_keep_or_archive')) < 10 \
                 ON CONFLICT(id) DO UPDATE SET source_ids = excluded.source_ids, \
                   payload = excluded.payload, confidence = excluded.confidence, \
                   status = 'awaiting_review', created_at = datetime('now'), resolved_at = NULL \
                 WHERE refinement_queue.status = 'superseded' \
                   AND refinement_queue.action = excluded.action",
                libsql::params![id, action, source_ids, payload, confidence],
            )
            .await
            .map_err(|error| WenlanError::VectorDb(format!("put cleanup review: {error}")))?;
        Ok(changed > 0)
    }

    /// Checks whether retro maintenance is blocked by an open review card.
    pub(crate) async fn has_pending_retro_review(&self) -> Result<bool, WenlanError> {
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT 1 FROM refinement_queue \
                 WHERE status IN ('pending', 'awaiting_review') \
                   AND action IN ('page_merge', 'page_keep_or_archive') \
                 LIMIT 1 OFFSET 9",
                (),
            )
            .await
            .map_err(|error| WenlanError::VectorDb(format!("pending retro probe: {error}")))?;
        rows.next()
            .await
            .map(|row| row.is_some())
            .map_err(|error| WenlanError::VectorDb(format!("pending retro probe row: {error}")))
    }

    /// Checks whether cross-space discovery already has an open review card.
    pub(crate) async fn has_pending_cross_space_discovery(&self) -> Result<bool, WenlanError> {
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT 1 FROM refinement_queue \
                 WHERE status IN ('pending', 'awaiting_review') \
                   AND action = 'cross_space_discovery' \
                 LIMIT 1",
                (),
            )
            .await
            .map_err(|error| {
                WenlanError::VectorDb(format!("pending cross-space discovery probe: {error}"))
            })?;
        rows.next().await.map(|row| row.is_some()).map_err(|error| {
            WenlanError::VectorDb(format!("pending cross-space discovery probe row: {error}"))
        })
    }
}
