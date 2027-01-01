// SPDX-License-Identifier: Apache-2.0
//! Looks: an HTML layout an AI tool drew for one page (migration 164,
//! UX-LOOK-1..6).
//!
//! A look is the page's own setting, not an original and not frontmatter, so
//! the page file and the vault stay byte for byte as they were. Every save is
//! a new row; the one before it stays as an inactive row so it can be put
//! back. A page has exactly one active look or none.

use super::MemoryDB;
use crate::error::WenlanError;
use wenlan_types::page_look::{PageLook, PageLookVersion};

fn db_err(context: &str) -> impl Fn(libsql::Error) -> WenlanError + '_ {
    move |e| WenlanError::VectorDb(format!("{context}: {e}"))
}

fn look_from_row(row: &libsql::Row) -> PageLook {
    PageLook {
        id: row.get::<i64>(0).unwrap_or_default(),
        html: row.get::<String>(1).unwrap_or_default(),
        api: row.get::<i64>(2).unwrap_or(1).max(0) as u32,
        kept_at: row.get::<i64>(3).unwrap_or_default(),
        session: row.get::<Option<String>>(4).unwrap_or(None),
        last_error: row.get::<Option<String>>(5).unwrap_or(None),
    }
}

const LOOK_COLUMNS: &str = "id, html, api, kept_at, session, last_error";

/// When a look was last shown, in milliseconds, for ordering. A look kept
/// before migration 179 recorded that has no `shown_until`, so it falls back
/// to when it was made, which is all that is known about it.
const SHOWN_LAST: &str = "COALESCE(shown_until, kept_at * 1000)";

/// Take the page's active look off, remembering when it stopped being shown,
/// so the look before the next one is the one that was showing and not the
/// newest one made. `except` is a look that is about to be made active: it
/// never stopped being shown, so it is left alone.
///
/// Milliseconds, and at least one past the latest this page already holds:
/// `kept_at` is whole seconds, and putting a look back and replacing it
/// inside one second (or one millisecond, or after the clock steps back)
/// must still order the way it happened.
async fn stop_showing(
    conn: &libsql::Connection,
    page_id: &str,
    except: Option<i64>,
) -> Result<(), WenlanError> {
    conn.execute(
        &format!(
            "UPDATE page_looks
                SET active = 0,
                    shown_until = MAX(
                        ?2,
                        COALESCE(
                            (SELECT MAX({SHOWN_LAST}) FROM page_looks WHERE page_id = ?1),
                            0
                        ) + 1
                    )
              WHERE page_id = ?1 AND active = 1 AND (?3 IS NULL OR id != ?3)"
        ),
        libsql::params![page_id, chrono::Utc::now().timestamp_millis(), except],
    )
    .await
    .map_err(db_err("stop showing look"))?;
    Ok(())
}

impl MemoryDB {
    /// Migration 164: the `page_looks` table. Created only when missing, so a
    /// crash before the version bump replays cleanly.
    pub(super) async fn migrate_164_page_looks(
        &self,
        prior_version: i64,
    ) -> Result<(), WenlanError> {
        self.backup_before_migration(164, prior_version).await?;
        let conn = self.conn.lock().await;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS page_looks (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 page_id TEXT NOT NULL,
                 html TEXT NOT NULL,
                 api INTEGER NOT NULL DEFAULT 1,
                 kept_at INTEGER NOT NULL,
                 session TEXT,
                 active INTEGER NOT NULL DEFAULT 0,
                 last_error TEXT
             );
             CREATE INDEX IF NOT EXISTS page_looks_page ON page_looks(page_id, kept_at);
             CREATE UNIQUE INDEX IF NOT EXISTS page_looks_one_active
                 ON page_looks(page_id) WHERE active = 1;",
        )
        .await
        .map_err(db_err("m164 table"))?;
        conn.execute("PRAGMA user_version = 164", ())
            .await
            .map_err(db_err("m164 bump"))?;
        log::info!("[migration] Migration 164 applied: page looks");
        Ok(())
    }

    /// Migration 179: `page_looks.shown_until`, when a look last stopped
    /// being shown (UX-LOOK-5). Nullable and never guessed for a look kept
    /// before it; those order by `kept_at`. Added only when missing, so a
    /// crash before the version bump replays cleanly.
    pub(super) async fn migrate_179_page_look_shown_until(
        &self,
        prior_version: i64,
    ) -> Result<(), WenlanError> {
        self.backup_before_migration(179, prior_version).await?;
        let conn = self.conn.lock().await;
        let has_column = {
            let mut rows = conn
                .query(
                    "SELECT 1 FROM pragma_table_info('page_looks')
                      WHERE name = 'shown_until'",
                    (),
                )
                .await
                .map_err(db_err("m179 columns"))?;
            rows.next()
                .await
                .map_err(db_err("m179 column row"))?
                .is_some()
        };
        if !has_column {
            conn.execute("ALTER TABLE page_looks ADD COLUMN shown_until INTEGER", ())
                .await
                .map_err(db_err("m179 add column"))?;
        }
        conn.execute("PRAGMA user_version = 179", ())
            .await
            .map_err(db_err("m179 bump"))?;
        log::info!("[migration] Migration 179 applied: when a page look was shown last");
        Ok(())
    }

    /// The page's active look, or `None` when it has none.
    pub async fn get_active_page_look(
        &self,
        page_id: &str,
    ) -> Result<Option<PageLook>, WenlanError> {
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                &format!(
                    "SELECT {LOOK_COLUMNS} FROM page_looks
                      WHERE page_id = ?1 AND active = 1"
                ),
                libsql::params![page_id],
            )
            .await
            .map_err(db_err("get active look"))?;
        Ok(rows
            .next()
            .await
            .map_err(db_err("active look row"))?
            .map(|row| look_from_row(&row)))
    }

    /// Whether each of `page_ids` has an active look, for a list of pages.
    pub async fn page_ids_with_look(
        &self,
        page_ids: &[String],
    ) -> Result<std::collections::HashSet<String>, WenlanError> {
        let mut found = std::collections::HashSet::new();
        if page_ids.is_empty() {
            return Ok(found);
        }
        let conn = self.conn.lock().await;
        for chunk in page_ids.chunks(500) {
            let marks = vec!["?"; chunk.len()].join(",");
            let mut rows = conn
                .query(
                    &format!(
                        "SELECT page_id FROM page_looks WHERE active = 1 AND page_id IN ({marks})"
                    ),
                    chunk
                        .iter()
                        .map(|id| libsql::Value::Text(id.clone()))
                        .collect::<Vec<_>>(),
                )
                .await
                .map_err(db_err("pages with look"))?;
            while let Some(row) = rows.next().await.map_err(db_err("pages with look row"))? {
                if let Ok(id) = row.get::<String>(0) {
                    found.insert(id);
                }
            }
        }
        Ok(found)
    }

    /// Save `html` as the page's look. The previous active look stays as an
    /// inactive version. Saving the HTML that is already active changes
    /// nothing and returns `(its id, false)`.
    pub async fn set_page_look(
        &self,
        page_id: &str,
        html: &str,
        api: u32,
        session: Option<&str>,
    ) -> Result<(i64, bool), WenlanError> {
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT id, html FROM page_looks WHERE page_id = ?1 AND active = 1",
                libsql::params![page_id],
            )
            .await
            .map_err(db_err("set look read"))?;
        if let Some(row) = rows.next().await.map_err(db_err("set look row"))? {
            let id = row.get::<i64>(0).unwrap_or_default();
            if row.get::<String>(1).ok().as_deref() == Some(html) {
                return Ok((id, false));
            }
        }
        drop(rows);
        conn.execute("BEGIN IMMEDIATE", ())
            .await
            .map_err(db_err("set look begin"))?;
        let result = async {
            stop_showing(&conn, page_id, None).await?;
            conn.execute(
                "INSERT INTO page_looks (page_id, html, api, kept_at, session, active)
                 VALUES (?1, ?2, ?3, ?4, ?5, 1)",
                libsql::params![
                    page_id,
                    html,
                    i64::from(api),
                    chrono::Utc::now().timestamp(),
                    session
                ],
            )
            .await
            .map_err(db_err("set look insert"))?;
            Ok::<i64, WenlanError>(conn.last_insert_rowid())
        }
        .await;
        match result {
            Ok(id) => {
                conn.execute("COMMIT", ())
                    .await
                    .map_err(db_err("set look commit"))?;
                Ok((id, true))
            }
            Err(error) => {
                let _ = conn.execute("ROLLBACK", ()).await;
                Err(error)
            }
        }
    }

    /// Take the page's look off. Every version stays, none is active. Returns
    /// the version that was active, so the removal can be undone.
    pub async fn remove_page_look(&self, page_id: &str) -> Result<Option<i64>, WenlanError> {
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT id FROM page_looks WHERE page_id = ?1 AND active = 1",
                libsql::params![page_id],
            )
            .await
            .map_err(db_err("remove look read"))?;
        let active = rows
            .next()
            .await
            .map_err(db_err("remove look row"))?
            .and_then(|row| row.get::<i64>(0).ok());
        drop(rows);
        if active.is_some() {
            // Only the look that was showing stops now; the earlier ones
            // keep the time each of them stopped.
            stop_showing(&conn, page_id, None).await?;
        }
        Ok(active)
    }

    /// Make an earlier version the page's look. `version` names it; `None`
    /// takes the version shown most recently that is not active: the one
    /// the look showing now replaced, or the one last taken off, never
    /// simply the newest one made.
    /// Returns the version now active, or `None` when there is none to bring
    /// back.
    pub async fn restore_page_look(
        &self,
        page_id: &str,
        version: Option<i64>,
    ) -> Result<Option<i64>, WenlanError> {
        let conn = self.conn.lock().await;
        let mut rows = match version {
            Some(id) => {
                conn.query(
                    "SELECT id FROM page_looks WHERE page_id = ?1 AND id = ?2",
                    libsql::params![page_id, id],
                )
                .await
            }
            None => {
                conn.query(
                    &format!(
                        "SELECT id FROM page_looks WHERE page_id = ?1 AND active = 0
                          ORDER BY {SHOWN_LAST} DESC, id DESC LIMIT 1"
                    ),
                    libsql::params![page_id],
                )
                .await
            }
        }
        .map_err(db_err("restore look read"))?;
        let Some(target) = rows
            .next()
            .await
            .map_err(db_err("restore look row"))?
            .and_then(|row| row.get::<i64>(0).ok())
        else {
            return Ok(None);
        };
        drop(rows);
        conn.execute("BEGIN IMMEDIATE", ())
            .await
            .map_err(db_err("restore look begin"))?;
        let result = async {
            stop_showing(&conn, page_id, Some(target)).await?;
            conn.execute(
                "UPDATE page_looks
                    SET active = 1, last_error = NULL, shown_until = NULL
                  WHERE id = ?1",
                libsql::params![target],
            )
            .await
            .map_err(db_err("restore look activate"))?;
            Ok::<(), WenlanError>(())
        }
        .await;
        match result {
            Ok(()) => {
                conn.execute("COMMIT", ())
                    .await
                    .map_err(db_err("restore look commit"))?;
                Ok(Some(target))
            }
            Err(error) => {
                let _ = conn.execute("ROLLBACK", ()).await;
                Err(error)
            }
        }
    }

    /// Every kept version of the page's look: the one showing first, then
    /// the one shown most recently, so the second is the look the first
    /// replaced even when a newer one was made and put aside in between.
    pub async fn list_page_look_versions(
        &self,
        page_id: &str,
    ) -> Result<Vec<PageLookVersion>, WenlanError> {
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                &format!(
                    "SELECT id, kept_at, session, active, LENGTH(CAST(html AS BLOB)),
                            shown_until
                       FROM page_looks WHERE page_id = ?1
                      ORDER BY active DESC, {SHOWN_LAST} DESC, id DESC"
                ),
                libsql::params![page_id],
            )
            .await
            .map_err(db_err("list look versions"))?;
        let mut out = Vec::new();
        while let Some(row) = rows.next().await.map_err(db_err("look version row"))? {
            out.push(PageLookVersion {
                id: row.get::<i64>(0).unwrap_or_default(),
                kept_at: row.get::<i64>(1).unwrap_or_default(),
                shown_until: row.get::<Option<i64>>(5).unwrap_or(None),
                session: row.get::<Option<String>>(2).unwrap_or(None),
                active: row.get::<i64>(3).unwrap_or_default() == 1,
                bytes: row.get::<i64>(4).unwrap_or_default(),
            });
        }
        Ok(out)
    }

    /// Record what went wrong while showing the active look, so the AI can
    /// read it when asked to fix the look. Returns false when the page has no
    /// active look.
    pub async fn record_page_look_error(
        &self,
        page_id: &str,
        message: &str,
    ) -> Result<bool, WenlanError> {
        let conn = self.conn.lock().await;
        let changed = conn
            .execute(
                "UPDATE page_looks SET last_error = ?2 WHERE page_id = ?1 AND active = 1",
                libsql::params![page_id, message],
            )
            .await
            .map_err(db_err("record look error"))?;
        Ok(changed > 0)
    }
}
