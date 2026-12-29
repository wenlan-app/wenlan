// SPDX-License-Identifier: Apache-2.0
//! What each original a page names looked like when it was
//! first seen or last said to be fine (`crate::page_files`). It describes this
//! computer's disk, so it is never copied to another one: there, or after a
//! restore, each file is seen for the first time again.
use super::MemoryDB;
use crate::error::WenlanError;
use crate::page_files::{CardPage, Seen};
use std::collections::HashMap;
use wenlan_types::page_files::PageFile;

pub(super) const PAGE_FILES_DDL: &str = "
    CREATE TABLE IF NOT EXISTS page_files (
        page_id TEXT NOT NULL,
        path TEXT NOT NULL,
        seen TEXT,
        stopped INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (page_id, path)
    );";

pub struct PageFileRow {
    pub seen: Option<Seen>,
    pub stopped: bool,
}

fn sql(error: libsql::Error) -> WenlanError {
    WenlanError::VectorDb(format!("page_files: {error}"))
}

impl MemoryDB {
    pub(crate) async fn page_file_rows(
        &self,
        page_id: &str,
    ) -> Result<HashMap<String, PageFileRow>, WenlanError> {
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT path, seen, stopped FROM page_files WHERE page_id = ?1",
                libsql::params![page_id],
            )
            .await
            .map_err(sql)?;
        let mut out = HashMap::new();
        while let Some(row) = rows.next().await.map_err(sql)? {
            let seen: Option<String> = row.get(1).map_err(sql)?;
            out.insert(
                row.get(0).map_err(sql)?,
                PageFileRow {
                    seen: seen.map(|json| serde_json::from_str(&json)).transpose()?,
                    stopped: row.get::<i64>(2).map_err(sql)? != 0,
                },
            );
        }
        Ok(out)
    }

    /// Every other page in use that has a material card, or that may name one of
    /// `files` or something in it, newest change first.
    pub async fn other_card_pages(
        &self,
        page_id: &str,
        files: &[PageFile],
    ) -> Result<Vec<CardPage>, WenlanError> {
        let names: Vec<String> = files
            .iter()
            .filter_map(|file| file.path.split(['/', '\\']).rfind(|step| !step.is_empty()))
            .map(str::to_lowercase)
            .collect();
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT id, title, content FROM pages
                 WHERE status = 'active' AND id <> ?1 AND (content LIKE '%[!material]%'
                   OR content LIKE '%`/%' OR content LIKE '%`~/%' OR content LIKE '%`_:%')
                 ORDER BY last_modified DESC, id",
                libsql::params![page_id],
            )
            .await
            .map_err(sql)?;
        let mut out = Vec::new();
        while let Some(row) = rows.next().await.map_err(sql)? {
            out.push(CardPage {
                id: row.get(0).map_err(sql)?,
                title: row.get(1).map_err(sql)?,
                content: row.get(2).map_err(sql)?,
            });
        }
        drop(rows);
        // Reading that much text must not keep others from the library.
        drop(conn);
        out.retain(|page| {
            // A table writes a `|` in a name as `\|`.
            let text = page.content.to_lowercase().replace("\\|", "|");
            text.contains("[!material]") || names.iter().any(|name| text.contains(name))
        });
        Ok(out)
    }

    /// Remember `now` in place of `before`, unless the row changed meanwhile.
    pub(crate) async fn remember_page_file(
        &self,
        page_id: &str,
        path: &str,
        before: Option<&Seen>,
        now: &Seen,
    ) -> Result<(), WenlanError> {
        let before = before.map(serde_json::to_string).transpose()?;
        let now = serde_json::to_string(now)?;
        let conn = self.conn.lock().await;
        conn.execute(
            "INSERT INTO page_files (page_id, path, seen) VALUES (?1, ?2, ?3)
             ON CONFLICT(page_id, path) DO UPDATE SET seen = excluded.seen
             WHERE page_files.seen IS ?4 AND page_files.stopped = 0",
            libsql::params![page_id, path, now, before],
        )
        .await
        .map_err(sql)?;
        Ok(())
    }

    /// Follow the file from how it is `now`, also when it was stopped.
    pub(crate) async fn settle_page_file_as(
        &self,
        page_id: &str,
        path: &str,
        now: &Seen,
    ) -> Result<(), WenlanError> {
        let now = serde_json::to_string(now)?;
        let conn = self.conn.lock().await;
        conn.execute(
            "INSERT INTO page_files (page_id, path, seen) VALUES (?1, ?2, ?3)
             ON CONFLICT(page_id, path) DO UPDATE SET seen = excluded.seen, stopped = 0",
            libsql::params![page_id, path, now],
        )
        .await
        .map_err(sql)?;
        Ok(())
    }

    /// Follow a stopped file again from how it was last seen; false when it was not stopped.
    pub(crate) async fn follow_page_file(
        &self,
        page_id: &str,
        path: &str,
    ) -> Result<bool, WenlanError> {
        let conn = self.conn.lock().await;
        let followed = conn
            .execute(
                "UPDATE page_files SET stopped = 0
                 WHERE page_id = ?1 AND path = ?2 AND stopped = 1",
                libsql::params![page_id, path],
            )
            .await
            .map_err(sql)?;
        Ok(followed > 0)
    }

    pub(crate) async fn stop_page_file(
        &self,
        page_id: &str,
        path: &str,
    ) -> Result<(), WenlanError> {
        let conn = self.conn.lock().await;
        conn.execute(
            "INSERT INTO page_files (page_id, path, stopped) VALUES (?1, ?2, 1)
             ON CONFLICT(page_id, path) DO UPDATE SET stopped = 1",
            libsql::params![page_id, path],
        )
        .await
        .map_err(sql)?;
        Ok(())
    }

    pub(super) async fn migrate_178_page_files(
        &self,
        prior_version: i64,
    ) -> Result<(), WenlanError> {
        self.backup_before_migration(178, prior_version).await?;
        let conn = self.conn.lock().await;
        conn.execute_batch(PAGE_FILES_DDL).await.map_err(sql)?;
        conn.execute("PRAGMA user_version = 178", ())
            .await
            .map_err(sql)?;
        log::info!("[migration] Migration 178 applied: page_files");
        Ok(())
    }
}

/// A deleted page's rows go with it.
pub(super) async fn delete_for_page(
    conn: &libsql::Connection,
    page_id: &str,
) -> Result<(), libsql::Error> {
    conn.execute(
        "DELETE FROM page_files WHERE page_id = ?1",
        libsql::params![page_id],
    )
    .await?;
    Ok(())
}

/// The page a merge keeps takes over what the absorbed one's cards followed.
pub(super) async fn carry_into_survivor(
    conn: &libsql::Connection,
    absorbed_id: &str,
    survivor_id: &str,
) -> Result<(), libsql::Error> {
    conn.execute(
        "INSERT OR IGNORE INTO page_files (page_id, path, seen, stopped)
         SELECT ?2, path, seen, stopped FROM page_files WHERE page_id = ?1",
        libsql::params![absorbed_id, survivor_id],
    )
    .await?;
    Ok(())
}
