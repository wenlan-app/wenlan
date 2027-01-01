// SPDX-License-Identifier: Apache-2.0
//! One-time repair for page summaries written by the old "first bullet
//! anywhere" rule (fixed in #642 to "first prose sentence"). Pages distilled
//! before that fix keep their bullet, which on a page with an Open Questions
//! list is a question standing in for the page's claim. Nothing rewrites an
//! existing page's summary without an LLM pass, so the daemon reconciles
//! them once at start, and leaves every summary somebody wrote (UX-FIND-13).

use super::MemoryDB;
use crate::citations::{normalize_markers, strip_markers};
use crate::error::WenlanError;
use crate::synthesis::distill::extract_page_summary;

/// `app_metadata` marker of the one-time repair.
const SUMMARIES_REPAIRED_MARKER: &str = "page_summaries_repaired_v1";

fn db_err(context: &str) -> impl Fn(libsql::Error) -> WenlanError + '_ {
    move |error| WenlanError::VectorDb(format!("summary backfill {context}: {error}"))
}

/// Whether Wenlan took `summary` from `body` by itself: its first sentence,
/// or its first bullet by the rule before #642. Any other summary was
/// written by somebody and is not Wenlan's to replace. Source marks and
/// spacing don't count: a line was once taken before its marks were checked.
fn taken_from_body(summary: &str, body: &str) -> bool {
    let words = |text: &str| -> String {
        strip_markers(&normalize_markers(text))
            .split_whitespace()
            .collect()
    };
    let summary = words(summary);
    let first_bullet = body.lines().find_map(|line| line.strip_prefix("- "));
    extract_page_summary(body).is_some_and(|first| words(&first) == summary)
        || first_bullet.is_some_and(|bullet| words(bullet) == summary)
}

/// Whether the page's line in the page list is one Wenlan took from its
/// body, source marks and spacing aside. A summary somebody wrote
/// separately is not, and stays theirs. `None` when the page has no
/// summary (NULL or empty), so a caller can tell no line from their line.
pub(super) async fn summary_follows_body(
    conn: &libsql::Connection,
    page_id: &str,
) -> Result<Option<bool>, WenlanError> {
    let error = |e| WenlanError::VectorDb(format!("page summary read: {e}"));
    let mut rows = conn
        .query(
            "SELECT summary, content FROM pages WHERE id = ?1",
            libsql::params![page_id],
        )
        .await
        .map_err(error)?;
    let Some(row) = rows.next().await.map_err(error)? else {
        return Ok(Some(false));
    };
    let summary: Option<String> = row.get(0).map_err(error)?;
    let content: String = row.get(1).map_err(error)?;
    Ok(match summary {
        Some(summary) if !summary.is_empty() => Some(taken_from_body(&summary, &content)),
        _ => None,
    })
}

pub(super) async fn set_summary_from_body(
    conn: &libsql::Connection,
    page_id: &str,
    content: &str,
) -> Result<(), WenlanError> {
    conn.execute(
        "UPDATE pages SET summary = ?1 WHERE id = ?2",
        libsql::params![extract_page_summary(content), page_id],
    )
    .await
    .map_err(|e| WenlanError::VectorDb(format!("page summary write: {e}")))?;
    Ok(())
}

impl MemoryDB {
    /// Give a distilled, machine-owned page the first prose sentence of its
    /// body as its summary, where the page has none. Once per database, do
    /// the same where the stored summary is one Wenlan took from the page's
    /// text as it is now, by an older rule, and on every page, also one a
    /// human edited or wrote, where it is one Wenlan took from an earlier
    /// version and a correction left behind: no later rewrite would touch
    /// it, because it no longer follows the body. A summary somebody wrote
    /// stays. The changes and the marker land
    /// together, so a pass that stops halfway runs again whole. Returns the
    /// number of pages changed. `last_modified` is untouched so the pass does
    /// not surface as recent activity.
    pub async fn backfill_page_summaries(&self) -> Result<usize, WenlanError> {
        let conn = self.conn.lock().await;
        let mut marker = conn
            .query(
                "SELECT 1 FROM app_metadata WHERE key = ?1",
                libsql::params![SUMMARIES_REPAIRED_MARKER],
            )
            .await
            .map_err(db_err("marker"))?;
        let repaired = marker.next().await.map_err(db_err("marker row"))?.is_some();
        drop(marker);
        let mut rows = conn
            .query(
                "SELECT id, summary, content, own FROM (
                     SELECT id, summary, content,
                            COALESCE(creation_kind, 'distilled') = 'distilled'
                              AND COALESCE(user_edited, 0) = 0 AS own
                       FROM pages)
                  WHERE CASE WHEN COALESCE(summary, '') = '' THEN own ELSE ?1 = 0 END",
                libsql::params![i64::from(repaired)],
            )
            .await
            .map_err(db_err("select"))?;
        let mut updates: Vec<(String, Option<String>)> = Vec::new();
        // Summaries that do not come from the page's text as it is now.
        let mut unsure: Vec<(String, String, Option<String>)> = Vec::new();
        while let Some(row) = rows.next().await.map_err(db_err("row"))? {
            let id: String = row.get(0).map_err(db_err("id"))?;
            let stored: Option<String> = row.get(1).map_err(db_err("summary"))?;
            let content: String = row.get(2).map_err(db_err("content"))?;
            let own = row.get::<i64>(3).map_err(db_err("own"))? != 0;
            let derived = extract_page_summary(&content);
            if derived == stored {
                continue;
            }
            match stored {
                Some(stored) if !stored.is_empty() && !taken_from_body(&stored, &content) => {
                    unsure.push((id, stored, derived));
                }
                _ if own => updates.push((id, derived)),
                _ => {}
            }
        }
        drop(rows);
        for (id, stored, derived) in unsure {
            let mut earlier = conn
                .query(
                    "SELECT content FROM page_history WHERE page_id = ?1 ORDER BY version DESC",
                    libsql::params![id.clone()],
                )
                .await
                .map_err(db_err("history"))?;
            while let Some(row) = earlier.next().await.map_err(db_err("history row"))? {
                let content: String = row.get(0).map_err(db_err("history content"))?;
                if taken_from_body(&stored, &content) {
                    updates.push((id, derived));
                    break;
                }
            }
        }
        if repaired && updates.is_empty() {
            return Ok(0);
        }
        conn.execute("BEGIN IMMEDIATE", ())
            .await
            .map_err(db_err("begin"))?;
        let write: Result<(), WenlanError> = async {
            for (id, summary) in &updates {
                conn.execute(
                    "UPDATE pages SET summary = ?1 WHERE id = ?2",
                    libsql::params![summary.clone(), id.clone()],
                )
                .await
                .map_err(db_err("update"))?;
            }
            conn.execute(
                "INSERT INTO app_metadata (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO NOTHING",
                libsql::params![SUMMARIES_REPAIRED_MARKER, updates.len().to_string()],
            )
            .await
            .map_err(db_err("marker write"))?;
            Ok(())
        }
        .await;
        match write {
            Ok(()) => {
                super::commit_or_rollback(&conn)
                    .await
                    .map_err(db_err("commit"))?;
                Ok(updates.len())
            }
            Err(error) => {
                let _ = conn.execute("ROLLBACK", ()).await;
                Err(error)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::db::tests::test_db;

    const BODY: &str = "Tally stores all data in one SQLite file next to the app [2][6]. \
The app process is the only writer [3].\n\n## Open Questions\n\
- Is there evidence that iCloud backups have ever failed?\n";
    const OLD_BULLET: &str = "Is there evidence that iCloud backups have ever failed?";

    #[tokio::test]
    async fn rewrites_a_first_bullet_summary_to_the_first_sentence() {
        let (db, _dir) = test_db().await;
        let now = chrono::Utc::now().to_rfc3339();
        db.insert_page(
            "page_old_rule",
            "Tally",
            Some(OLD_BULLET),
            BODY,
            None,
            None,
            &[],
            &now,
        )
        .await
        .unwrap();

        assert_eq!(db.backfill_page_summaries().await.unwrap(), 1);
        let page = db.get_page("page_old_rule").await.unwrap().unwrap();
        assert_eq!(
            page.summary.as_deref(),
            Some("Tally stores all data in one SQLite file next to the app.")
        );

        // Idempotent: a second pass finds nothing to change.
        assert_eq!(db.backfill_page_summaries().await.unwrap(), 0);
    }

    #[tokio::test]
    async fn leaves_human_edited_and_non_distilled_pages_alone() {
        let (db, _dir) = test_db().await;
        let now = chrono::Utc::now().to_rfc3339();
        for id in ["page_human", "page_authored"] {
            db.insert_page(id, "Tally", Some(OLD_BULLET), BODY, None, None, &[], &now)
                .await
                .unwrap();
        }
        {
            let conn = db.test_primary_session().await;
            conn.execute(
                "UPDATE pages SET user_edited = 1 WHERE id = 'page_human'",
                (),
            )
            .await
            .unwrap();
            conn.execute(
                "UPDATE pages SET creation_kind = 'authored' WHERE id = 'page_authored'",
                (),
            )
            .await
            .unwrap();
        }

        assert_eq!(db.backfill_page_summaries().await.unwrap(), 0);
        for id in ["page_human", "page_authored"] {
            let page = db.get_page(id).await.unwrap().unwrap();
            assert_eq!(page.summary.as_deref(), Some(OLD_BULLET));
        }
    }

    #[tokio::test]
    async fn ux_find_13_a_start_keeps_a_summary_someone_wrote() {
        let (db, _dir) = test_db().await;
        let now = chrono::Utc::now().to_rfc3339();
        let own = "How Tally keeps its data, and what is still open";
        let summary_of = |id: &'static str| {
            let db = &db;
            async move { db.get_page(id).await.unwrap().unwrap().summary }
        };
        db.insert_page("page_own", "Own", Some(own), BODY, None, None, &[], &now)
            .await
            .unwrap();
        // Taken by Wenlan before its source marks were checked.
        db.insert_page(
            "page_marks",
            "Marks",
            Some("Tally stores all data in one SQLite file next to the app [2, 6]."),
            BODY,
            None,
            None,
            &[],
            &now,
        )
        .await
        .unwrap();
        // A line left behind by a correction made before corrections took
        // their line along: the first sentence of an earlier version.
        db.insert_page(
            "page_left_behind",
            "Launch",
            Some("The launch is on March 3."),
            "The launch is on March 3. Plans start at $12.",
            None,
            None,
            &[],
            &now,
        )
        .await
        .unwrap();
        db.update_page_content(
            "page_left_behind",
            "The launch is on April 7. Plans start at $12.",
            &[],
            "agent_edit",
        )
        .await
        .unwrap();
        db.update_page_summary("page_left_behind", Some("The launch is on March 3."))
            .await
            .unwrap();

        for (id, line, mark) in [
            (
                "page_edited",
                "The launch is on March 3.",
                "user_edited = 1",
            ),
            (
                "page_written",
                "The launch is on March 3.",
                "creation_kind = 'authored'",
            ),
            ("page_edited_own", own, "user_edited = 1"),
        ] {
            let before = "The launch is on March 3. Plans start at $12.";
            db.insert_page(id, id, Some(line), before, None, None, &[], &now)
                .await
                .unwrap();
            db.update_page_content(
                id,
                "The launch is on April 7. Plans start at $12.",
                &[],
                "agent_edit",
            )
            .await
            .unwrap();
            db.update_page_summary(id, Some(line)).await.unwrap();
            let conn = db.test_primary_session().await;
            conn.execute(
                &format!("UPDATE pages SET {mark} WHERE id = ?1"),
                libsql::params![id],
            )
            .await
            .unwrap();
        }

        // The first start after the upgrade.
        assert_eq!(db.backfill_page_summaries().await.unwrap(), 4);
        assert_eq!(
            summary_of("page_marks").await.as_deref(),
            Some("Tally stores all data in one SQLite file next to the app.")
        );
        assert_eq!(summary_of("page_own").await.as_deref(), Some(own));
        assert_eq!(
            summary_of("page_left_behind").await.as_deref(),
            Some("The launch is on April 7.")
        );

        // So is the line of a page the person edited or wrote.
        for id in ["page_edited", "page_written"] {
            assert_eq!(
                summary_of(id).await.as_deref(),
                Some("The launch is on April 7."),
                "{id}"
            );
        }
        assert_eq!(
            summary_of("page_edited_own").await.as_deref(),
            Some(own),
            "their own line on a page they edited"
        );

        // Every later start: the repair is over, so even a summary in the
        // words of an earlier version stays, and a page without one gets it.
        db.update_page_summary("page_left_behind", Some("The launch is on March 3."))
            .await
            .unwrap();
        for (id, none) in [("page_none", None), ("page_blank", Some(""))] {
            db.insert_page(id, id, none, BODY, None, None, &[], &now)
                .await
                .unwrap();
        }
        assert_eq!(db.backfill_page_summaries().await.unwrap(), 2);
        assert_eq!(summary_of("page_own").await.as_deref(), Some(own));
        assert_eq!(
            summary_of("page_left_behind").await.as_deref(),
            Some("The launch is on March 3.")
        );
        for id in ["page_none", "page_blank"] {
            assert_eq!(
                summary_of(id).await.as_deref(),
                Some("Tally stores all data in one SQLite file next to the app.")
            );
        }
    }

    #[tokio::test]
    async fn ux_find_13_a_correction_reaches_the_page_list_without_a_restart() {
        let (db, _dir) = test_db().await;
        let now = chrono::Utc::now().to_rfc3339();
        let body = "The launch is on March 3. Plans start at $12.";
        for (id, summary) in [
            ("page_derived", "The launch is on March 3."),
            ("page_own_words", "All about the launch"),
        ] {
            db.insert_page(id, id, Some(summary), body, None, None, &[], &now)
                .await
                .unwrap();
            db.update_page_content(
                id,
                "The launch is on April 7. Plans start at $12.",
                &[],
                "agent_edit",
            )
            .await
            .unwrap();
        }

        let listed = db.list_pages("active", 10, 0).await.unwrap();
        let line = |id: &str| {
            let page = listed.iter().find(|page| page.id == id).unwrap();
            page.summary.clone()
        };
        assert_eq!(
            line("page_derived").as_deref(),
            Some("The launch is on April 7.")
        );
        assert_eq!(
            line("page_own_words").as_deref(),
            Some("All about the launch")
        );
    }
}
