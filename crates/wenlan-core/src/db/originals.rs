// SPDX-License-Identifier: Apache-2.0
//! Originals kept from imported chats (migration 147).
//!
//! A chat export carries more than text: Claude artifacts and ChatGPT
//! canvases. The importer keeps each as a file under
//! `<data root>/originals/<vendor>/<conversation id>/` and gives it a page
//! whose `creation_kind` is `original`. This table records, for each such
//! page, where the original came from (vendor, the vendor's conversation id
//! and URL, the artifact's own id) and where its file is, so the page can
//! open the conversation in the original AI tool.
//!
//! Migration 147 also widens `pages.creation_kind`'s CHECK to admit
//! `'original'`, with the same `writable_schema` text patch migration 92 used
//! to admit `'entity'`.

use super::MemoryDB;
use crate::error::WenlanError;

pub(super) const ORIGINALS_DDL: &str = "
    CREATE TABLE IF NOT EXISTS originals (
        page_id TEXT PRIMARY KEY,
        vendor TEXT NOT NULL,
        conversation_id TEXT NOT NULL,
        artifact_id TEXT NOT NULL,
        kind TEXT NOT NULL,
        title TEXT,
        file_path TEXT NOT NULL,
        conversation_url TEXT NOT NULL,
        written_at INTEGER,
        imported_at INTEGER NOT NULL,
        UNIQUE(vendor, conversation_id, artifact_id)
    );
    CREATE INDEX IF NOT EXISTS originals_conversation ON originals(vendor, conversation_id);
";

const CREATION_KIND_CHECK_BEFORE: &str =
    "creation_kind IN ('distilled','authored','research','imported','source','entity')";
const CREATION_KIND_CHECK_AFTER: &str =
    "creation_kind IN ('distilled','authored','research','imported','source','entity','original')";

/// One kept original, as recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OriginalRecord {
    pub page_id: String,
    pub vendor: String,
    pub conversation_id: String,
    pub artifact_id: String,
    pub kind: String,
    pub title: Option<String>,
    /// Relative to the data root, with `/` separators.
    pub file_path: String,
    pub conversation_url: String,
    /// When the AI last wrote it in the chat (unix seconds), when known.
    pub written_at: Option<i64>,
    pub imported_at: i64,
    /// The page of the older version this one replaces (migration 162).
    pub replaces: Option<String>,
}

impl OriginalRecord {
    /// Kept by an AI tool in a live session (`keep_session_original`), not
    /// brought in with an imported chat. An imported chat always has a link
    /// back to its conversation; a live session has none.
    pub fn kept_in_live_session(&self) -> bool {
        self.conversation_url.is_empty()
    }
}

fn db_error(context: &str) -> impl Fn(libsql::Error) -> WenlanError + '_ {
    move |e| WenlanError::VectorDb(format!("{context}: {e}"))
}

impl MemoryDB {
    /// Migration 147: the `originals` table and `'original'` in
    /// `pages.creation_kind`'s CHECK. Both steps are idempotent.
    pub(super) async fn migrate_147_originals(
        &self,
        prior_version: i64,
    ) -> Result<(), WenlanError> {
        self.backup_before_migration(147, prior_version).await?;
        let conn = self.conn.lock().await;
        conn.execute_batch(ORIGINALS_DDL)
            .await
            .map_err(db_error("m147 originals"))?;
        let current_sql: Option<String> = {
            let mut rows = conn
                .query(
                    "SELECT sql FROM sqlite_master WHERE type='table' AND name='pages'",
                    (),
                )
                .await
                .map_err(db_error("m147 read pages sql"))?;
            match rows.next().await.map_err(db_error("m147 pages sql row"))? {
                Some(row) => Some(
                    row.get::<String>(0)
                        .map_err(db_error("m147 pages sql col"))?,
                ),
                None => None,
            }
        };
        if let Some(sql) = current_sql {
            let patched = sql.replace(CREATION_KIND_CHECK_BEFORE, CREATION_KIND_CHECK_AFTER);
            if patched != sql {
                conn.execute("PRAGMA writable_schema=ON", ())
                    .await
                    .map_err(db_error("m147 writable on"))?;
                // Always turn writable_schema back off, even if the patch
                // fails, as migration 92 does.
                let patch = conn
                    .execute(
                        "UPDATE sqlite_master SET sql=?1 WHERE type='table' AND name='pages'",
                        libsql::params![patched],
                    )
                    .await
                    .map_err(db_error("m147 patch schema"));
                conn.execute("PRAGMA writable_schema=RESET", ())
                    .await
                    .map_err(db_error("m147 writable reset"))?;
                patch?;
            } else if !sql.contains(CREATION_KIND_CHECK_AFTER) && sql.contains("creation_kind IN") {
                log::warn!(
                    "[migration] m147: pages.creation_kind CHECK has an unexpected form; \
                     'original' pages cannot be created until it is widened"
                );
            }
        }
        conn.execute("PRAGMA user_version = 147", ())
            .await
            .map_err(db_error("m147 bump"))?;
        log::info!("[migration] Migration 147 applied: originals, creation_kind 'original'");
        Ok(())
    }

    /// Record a kept original. A second record for the same page, or for the
    /// same vendor, conversation and artifact, is refused.
    pub async fn insert_original(&self, record: &OriginalRecord) -> Result<(), WenlanError> {
        let conn = self.conn.lock().await;
        conn.execute(
            "INSERT INTO originals
                 (page_id, vendor, conversation_id, artifact_id, kind, title, file_path,
                  conversation_url, written_at, imported_at, replaces)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            libsql::params![
                record.page_id.as_str(),
                record.vendor.as_str(),
                record.conversation_id.as_str(),
                record.artifact_id.as_str(),
                record.kind.as_str(),
                record.title.as_deref(),
                record.file_path.as_str(),
                record.conversation_url.as_str(),
                record.written_at,
                record.imported_at,
                record.replaces.as_deref(),
            ],
        )
        .await
        .map_err(db_error("insert original"))?;
        // A conversation already left out as a small chore is offered again, so
        // what it just kept shows under a thing (UX-ART-4).
        conn.execute(
            "UPDATE conversation_labels SET work = 1, grouped_at = NULL
              WHERE tool = ?1 AND external_id = ?2 AND work = 0 AND title <> ''",
            libsql::params![record.vendor.as_str(), record.conversation_id.as_str()],
        )
        .await
        .map_err(db_error("offer conversation of original"))?;
        Ok(())
    }

    /// The original a page was made from, if it was made from one.
    pub async fn get_original(&self, page_id: &str) -> Result<Option<OriginalRecord>, WenlanError> {
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT page_id, vendor, conversation_id, artifact_id, kind, title, file_path,
                        conversation_url, written_at, imported_at, replaces
                 FROM originals WHERE page_id = ?1",
                libsql::params![page_id],
            )
            .await
            .map_err(db_error("get original"))?;
        Ok(rows
            .next()
            .await
            .map_err(db_error("get original row"))?
            .map(|row| record_from_row(&row)))
    }

    /// Whether another page's original is kept in the same file.
    pub(crate) async fn original_file_has_other_page(
        &self,
        record: &OriginalRecord,
    ) -> Result<bool, WenlanError> {
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT 1 FROM originals WHERE file_path = ?1 AND page_id != ?2 LIMIT 1",
                libsql::params![record.file_path.as_str(), record.page_id.as_str()],
            )
            .await
            .map_err(db_error("original file pages"))?;
        Ok(rows
            .next()
            .await
            .map_err(db_error("original file page row"))?
            .is_some())
    }

    /// Remove a deleted page's original. A later version that replaced it
    /// then names the version before it, so the rest stay one line.
    pub(crate) async fn delete_original(&self, record: &OriginalRecord) -> Result<(), WenlanError> {
        let conn = self.conn.lock().await;
        conn.execute(
            "UPDATE originals SET replaces = ?2 WHERE replaces = ?1",
            libsql::params![record.page_id.as_str(), record.replaces.as_deref()],
        )
        .await
        .map_err(db_error("relink original versions"))?;
        conn.execute(
            "DELETE FROM originals WHERE page_id = ?1",
            libsql::params![record.page_id.as_str()],
        )
        .await
        .map_err(db_error("delete original"))?;
        Ok(())
    }

    /// Every original kept for one conversation, in artifact id order.
    pub async fn originals_for_conversation(
        &self,
        vendor: &str,
        conversation_id: &str,
    ) -> Result<Vec<OriginalRecord>, WenlanError> {
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT page_id, vendor, conversation_id, artifact_id, kind, title, file_path,
                        conversation_url, written_at, imported_at, replaces
                 FROM originals WHERE vendor = ?1 AND conversation_id = ?2
                 ORDER BY artifact_id",
                libsql::params![vendor, conversation_id],
            )
            .await
            .map_err(db_error("originals for conversation"))?;
        let mut out = Vec::new();
        while let Some(row) = rows.next().await.map_err(db_error("original row"))? {
            out.push(record_from_row(&row));
        }
        Ok(out)
    }

    /// Migration 162: `originals.replaces`, the page of the older version a
    /// kept original replaces. Idempotent.
    pub(super) async fn migrate_162_original_versions(
        &self,
        prior_version: i64,
    ) -> Result<(), WenlanError> {
        self.backup_before_migration(162, prior_version).await?;
        let conn = self.conn.lock().await;
        let has_column = {
            let mut rows = conn
                .query(
                    "SELECT 1 FROM pragma_table_info('originals') WHERE name = 'replaces'",
                    (),
                )
                .await
                .map_err(db_error("m162 columns"))?;
            rows.next()
                .await
                .map_err(db_error("m162 column row"))?
                .is_some()
        };
        if !has_column {
            conn.execute("ALTER TABLE originals ADD COLUMN replaces TEXT", ())
                .await
                .map_err(db_error("m162 add column"))?;
        }
        conn.execute(
            "CREATE INDEX IF NOT EXISTS originals_replaces ON originals(replaces)",
            (),
        )
        .await
        .map_err(db_error("m162 index"))?;
        conn.execute("PRAGMA user_version = 162", ())
            .await
            .map_err(db_error("m162 bump"))?;
        Ok(())
    }

    /// The originals that name `page_id` as the version they replace, whose
    /// pages still exist, newest first.
    pub async fn originals_replacing(
        &self,
        page_id: &str,
    ) -> Result<Vec<OriginalRecord>, WenlanError> {
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT o.page_id, o.vendor, o.conversation_id, o.artifact_id, o.kind, o.title,
                        o.file_path, o.conversation_url, o.written_at, o.imported_at, o.replaces
                 FROM originals o JOIN pages p ON p.id = o.page_id
                 WHERE o.replaces = ?1
                 ORDER BY o.imported_at DESC, o.page_id",
                libsql::params![page_id],
            )
            .await
            .map_err(db_error("originals replacing"))?;
        let mut out = Vec::new();
        while let Some(row) = rows.next().await.map_err(db_error("replacing row"))? {
            out.push(record_from_row(&row));
        }
        Ok(out)
    }

    /// The most recently kept original whose own title is exactly `title`
    /// and whose page still exists.
    pub async fn latest_original_titled(
        &self,
        title: &str,
    ) -> Result<Option<OriginalRecord>, WenlanError> {
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT o.page_id, o.vendor, o.conversation_id, o.artifact_id, o.kind, o.title,
                        o.file_path, o.conversation_url, o.written_at, o.imported_at, o.replaces
                 FROM originals o JOIN pages p ON p.id = o.page_id
                 WHERE o.title = ?1
                 ORDER BY o.imported_at DESC, o.page_id DESC
                 LIMIT 1",
                libsql::params![title],
            )
            .await
            .map_err(db_error("latest original titled"))?;
        Ok(rows
            .next()
            .await
            .map_err(db_error("latest original row"))?
            .map(|row| record_from_row(&row)))
    }
}

fn record_from_row(row: &libsql::Row) -> OriginalRecord {
    OriginalRecord {
        page_id: row.get::<String>(0).unwrap_or_default(),
        vendor: row.get::<String>(1).unwrap_or_default(),
        conversation_id: row.get::<String>(2).unwrap_or_default(),
        artifact_id: row.get::<String>(3).unwrap_or_default(),
        kind: row.get::<String>(4).unwrap_or_default(),
        title: row.get::<Option<String>>(5).unwrap_or(None),
        file_path: row.get::<String>(6).unwrap_or_default(),
        conversation_url: row.get::<String>(7).unwrap_or_default(),
        written_at: row.get::<Option<i64>>(8).unwrap_or(None),
        imported_at: row.get::<i64>(9).unwrap_or(0),
        replaces: row.get::<Option<String>>(10).unwrap_or(None),
    }
}

#[cfg(test)]
impl MemoryDB {
    /// Test-only: one integer from a raw query.
    pub(crate) async fn originals_scalar_for_test(&self, sql: &str) -> i64 {
        let conn = self.conn.lock().await;
        let mut rows = conn.query(sql, ()).await.expect("test query");
        rows.next()
            .await
            .expect("test row")
            .expect("one row")
            .get::<i64>(0)
            .expect("an integer")
    }
}
