use super::{MemoryDB, WenlanError};
use crate::read_scope::ReadScope;

const MEMORY_COUNT_SQL: &str = "SELECT COUNT(*) FROM memories WHERE source != 'episode'";

impl MemoryDB {
    /// Total number of memories, retaining the legacy zero fallback after query creation.
    pub async fn count(&self) -> Result<u64, WenlanError> {
        let conn = self.conn.lock().await;
        let mut rows = query_count(&conn).await?;
        Ok(read_count(&mut rows).await.unwrap_or(0))
    }

    /// Total number of memories without converting direct observation failures to zero.
    pub async fn count_direct(&self) -> Result<u64, WenlanError> {
        let conn = self.conn.lock().await;
        let mut rows = query_count(&conn).await?;
        read_count(&mut rows).await
    }

    /// When a page last changed, in Unix seconds; `None` without pages.
    /// Entity pages don't count: the person never sees them as pages.
    pub(crate) async fn newest_page_change(&self) -> Result<Option<i64>, WenlanError> {
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT MAX(CAST(strftime('%s', last_modified) AS INTEGER)) FROM pages \
                 WHERE status = 'active' AND COALESCE(creation_kind, '') <> 'entity'",
                (),
            )
            .await
            .map_err(|error| WenlanError::VectorDb(format!("newest page: {error}")))?;
        let row = rows
            .next()
            .await
            .map_err(|error| WenlanError::VectorDb(format!("newest page row: {error}")))?;
        Ok(row.and_then(|row| row.get::<Option<i64>>(0).unwrap_or(None)))
    }
}

async fn query_count(conn: &libsql::Connection) -> Result<libsql::Rows, WenlanError> {
    conn.query(MEMORY_COUNT_SQL, ())
        .await
        .map_err(|error| WenlanError::VectorDb(format!("count: {error}")))
}

pub(super) async fn read_count(rows: &mut libsql::Rows) -> Result<u64, WenlanError> {
    let row = rows
        .next()
        .await
        .map_err(|error| WenlanError::VectorDb(format!("count row: {error}")))?
        .ok_or_else(|| WenlanError::VectorDb("count row: missing aggregate".to_string()))?;
    match row
        .get_value(0)
        .map_err(|error| WenlanError::VectorDb(format!("count decode: {error}")))?
    {
        libsql::Value::Integer(count) => u64::try_from(count)
            .map_err(|error| WenlanError::VectorDb(format!("count decode: {error}"))),
        libsql::Value::Null
        | libsql::Value::Real(_)
        | libsql::Value::Text(_)
        | libsql::Value::Blob(_) => Err(WenlanError::VectorDb(
            "count decode: expected integer".to_string(),
        )),
    }
}

/// The start of today on this computer, in Unix seconds. None where the
/// clock skips midnight.
pub(super) fn local_midnight() -> Option<i64> {
    chrono::Local::now()
        .date_naive()
        .and_hms_opt(0, 0, 0)?
        .and_local_timezone(chrono::Local)
        .earliest()
        .map(|midnight| midnight.timestamp())
}

/// Memories first saved at or after `since` and still standing. Saving a
/// memory again under its id restarts `created_at` with a higher version and
/// an empty changelog, so such a row is left out: when it was first saved is
/// no longer known. A hold or an undone forget also raises the version, but
/// writes the changelog. `merged_` rows are made from memories saved before.
pub(super) async fn count_saved_since(
    conn: &libsql::Connection,
    since: i64,
) -> Result<u64, WenlanError> {
    let sql = format!(
        "SELECT COUNT(DISTINCT m.source_id) FROM memories m \
         WHERE m.source = 'memory' AND m.chunk_index = 0 AND m.created_at >= ?1 \
         AND NOT (COALESCE(m.version, 1) > 1 AND m.created_at = m.last_modified \
                  AND COALESCE(m.changelog, '[]') = '[]') \
         AND m.source_id NOT LIKE 'merged\\_%' ESCAPE '\\' \
         AND COALESCE(m.is_recap, 0) = 0 AND COALESCE(m.pending_revision, 0) = 0 \
         AND COALESCE(m.semantic_unit, '') <> '{chat_turn}' \
         AND {standing} AND {not_held} AND {not_replaced} AND NOT {outdated}",
        chat_turn = super::chat_turns::CHAT_TURN_UNIT,
        standing = super::not_self_archived("m"),
        not_held = super::not_held("m"),
        not_replaced = super::not_hidden_by_superseder(&ReadScope::Global, "m"),
        outdated = super::superseder_archives(&ReadScope::Global, "m"),
    );
    let mut rows = conn
        .query(&sql, [since])
        .await
        .map_err(|error| WenlanError::VectorDb(format!("count saved: {error}")))?;
    read_count(&mut rows).await
}

#[cfg(test)]
#[path = "count_test.rs"]
mod tests;
