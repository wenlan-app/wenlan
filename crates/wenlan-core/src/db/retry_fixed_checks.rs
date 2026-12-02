// SPDX-License-Identifier: AGPL-3.0-only
//! Migration 172: give items that two since-fixed checks threw out one more
//! try.
//!
//! The short-title check rejected any title whose last word merely ENDED in
//! "and", "in", "of" ("Build Command", "Eye Strain"), so those memories gave
//! up after three tries. The citation check matched whole words only, so a
//! Chinese page (no spaces between words) almost never verified and its
//! refresh was discarded. Both checks are fixed; this resets the rows they
//! stranded so the background work picks them up again. Nothing here touches
//! a memory's or a page's text.
//!
//! The stored rows do not say which check threw an item out, so every
//! given-up title and every citation-gate page gets the one retry, plus pages
//! still carrying the retired `has_basis` label (nothing sets it any more).
//! An item that fails again for its own reason gives up again after the usual
//! three tries; the cost is a few extra model calls once.

use super::MemoryDB;
use crate::error::WenlanError;

impl MemoryDB {
    pub(super) async fn migrate_172_retry_fixed_checks(
        &self,
        prior_version: i64,
    ) -> Result<(), WenlanError> {
        self.backup_before_migration(172, prior_version).await?;
        let conn = self.conn.lock().await;
        conn.execute(
            "UPDATE enrichment_steps SET status = 'needs_retry', attempts = 0 \
             WHERE step_name = 'title_enrich' AND status = 'abandoned'",
            (),
        )
        .await
        .map_err(|e| WenlanError::VectorDb(format!("m172 title retry: {e}")))?;
        // Clearing the marker re-arms the automatic refresh of a page that is
        // still stale; a page whose sources are gone keeps its "needs you".
        conn.execute(
            "UPDATE pages SET refresh_blocked_reason = NULL \
             WHERE refresh_blocked_reason LIKE 'citation verification failed%' \
                OR refresh_blocked_reason = ?1",
            libsql::params![crate::synthesis::distill::REFRESH_BLOCKED_HAS_BASIS],
        )
        .await
        .map_err(|e| WenlanError::VectorDb(format!("m172 page retry: {e}")))?;
        conn.execute("PRAGMA user_version = 172", ())
            .await
            .map_err(|e| WenlanError::VectorDb(format!("m172 bump: {e}")))?;
        log::info!("[migration] Migration 172 applied: retry items the fixed checks threw out");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::db::tests::test_db;

    #[tokio::test]
    async fn migration_172_retries_stranded_titles_and_pages_only() {
        let (db, _dir) = test_db().await;
        db.insert_page_with_kind(
            "zh",
            "發布影片",
            None,
            "內容",
            None,
            Some("sp"),
            &[],
            "2026-12-01T00:00:00Z",
            "distilled",
            "confirmed",
            None,
            None,
        )
        .await
        .unwrap();
        db.insert_page_with_kind(
            "gone",
            "Gone",
            None,
            "Body",
            None,
            Some("sp"),
            &[],
            "2026-12-01T00:00:00Z",
            "distilled",
            "confirmed",
            None,
            None,
        )
        .await
        .unwrap();
        db.set_page_refresh_blocked_reason(
            "zh",
            "citation verification failed (0 verified, 6 unverified, 0 stripped)",
        )
        .await
        .unwrap();
        db.set_page_refresh_blocked_reason("gone", crate::steep::NEEDS_YOU_NO_SOURCES)
            .await
            .unwrap();
        {
            let conn = db.conn.lock().await;
            conn.execute_batch(
                "INSERT INTO enrichment_steps (source_id, step_name, status, error, attempts, updated_at, input_version) VALUES
                   ('m1', 'title_enrich', 'abandoned', 'title generation failed or output was rejected', 3, 1, 1),
                   ('m2', 'classify', 'abandoned', 'invalid', 3, 1, 1);",
            )
            .await
            .unwrap();
        }

        db.migrate_172_retry_fixed_checks(171).await.unwrap();

        let zh = db.get_page("zh").await.unwrap().unwrap();
        assert_eq!(zh.refresh_blocked_reason, None, "the Chinese page retries");
        let gone = db.get_page("gone").await.unwrap().unwrap();
        assert_eq!(
            gone.refresh_blocked_reason.as_deref(),
            Some(crate::steep::NEEDS_YOU_NO_SOURCES),
            "a page that needs the person keeps its marker"
        );
        let conn = db.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT source_id, status, attempts FROM enrichment_steps ORDER BY source_id",
                (),
            )
            .await
            .unwrap();
        let mut got = Vec::new();
        while let Some(row) = rows.next().await.unwrap() {
            got.push((
                row.get::<String>(0).unwrap(),
                row.get::<String>(1).unwrap(),
                row.get::<i64>(2).unwrap(),
            ));
        }
        assert_eq!(
            got,
            vec![
                ("m1".into(), "needs_retry".into(), 0),
                ("m2".into(), "abandoned".into(), 3),
            ]
        );
    }
}
