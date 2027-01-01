// SPDX-License-Identifier: Apache-2.0
//! Atomic source-correction links and undo receipts.

use super::{MemoryDB, WenlanError};
use crate::source_correction::{
    digest, CorrectedSource, LeftReason, LeftSource, PageToCheck, Receipt, SourceCorrectionUndo,
};

fn error() -> WenlanError {
    WenlanError::VectorDb("source correction could not be recorded".into())
}

fn key(id: &str) -> String {
    format!("source_correction:{id}")
}

async fn save(conn: &libsql::Connection, receipt: &Receipt) -> Result<(), WenlanError> {
    let value = serde_json::to_string(receipt).map_err(|_| error())?;
    conn.execute(
        "INSERT INTO app_metadata (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        libsql::params![key(&receipt.undo_id), value],
    )
    .await
    .map_err(|_| error())?;
    Ok(())
}

async fn receipt(conn: &libsql::Connection, id: &str) -> Result<Option<Receipt>, WenlanError> {
    let mut rows = conn
        .query(
            "SELECT value FROM app_metadata WHERE key = ?1",
            libsql::params![key(id)],
        )
        .await
        .map_err(|_| error())?;
    let Some(row) = rows.next().await.map_err(|_| error())? else {
        return Ok(None);
    };
    let raw: String = row.get(0).map_err(|_| error())?;
    serde_json::from_str(&raw).map(Some).map_err(|_| error())
}

fn seen_key(page_id: &str, source_id: &str) -> String {
    format!(
        "source_correction_seen:{}",
        serde_json::json!([page_id, source_id])
    )
}

pub(super) async fn seen(
    conn: &libsql::Connection,
    page_id: &str,
    source_id: &str,
) -> Result<bool, WenlanError> {
    let mut rows = conn.query(
        "SELECT a.value, COALESCE(m.authored_content, m.content) FROM app_metadata a JOIN memories m
         WHERE a.key = ?1 AND m.source = 'memory' AND m.source_id = ?2 AND m.chunk_index = 0
           AND m.pending_revision = 0 AND COALESCE(m.supersede_mode, '') <> 'evicted' LIMIT 1",
        libsql::params![seen_key(page_id, source_id), source_id],
    ).await.map_err(|_| error())?;
    let Some(row) = rows.next().await.map_err(|_| error())? else {
        return Ok(false);
    };
    Ok(row.get::<String>(0).map_err(|_| error())?
        == digest(&row.get::<String>(1).map_err(|_| error())?))
}

/// Empty for a source that is missing or forgotten.
async fn title(conn: &libsql::Connection, id: &str) -> Result<String, WenlanError> {
    let mut rows = conn
        .query(
            "SELECT title FROM memories WHERE source_id = ?1 AND chunk_index = 0 AND pending_revision = 0
             AND NOT EXISTS (SELECT 1 FROM memories gone WHERE gone.source_id = ?1
               AND gone.supersede_mode = 'evicted' AND json_valid(gone.changelog)
               AND json_extract(gone.changelog, '$[#-1].retirement') = 'forget') LIMIT 1",
            libsql::params![id],
        )
        .await
        .map_err(|_| error())?;
    Ok(match rows.next().await.map_err(|_| error())? {
        Some(row) => row.get(0).map_err(|_| error())?,
        None => String::new(),
    })
}

async fn follow_page(
    conn: &libsql::Connection,
    page_id: &str,
    old: &str,
    new: &str,
) -> Result<(), WenlanError> {
    let mut rows = conn.query(
        "SELECT citations, (EXISTS (SELECT 1 FROM json_each(COALESCE(source_memory_ids, '[]')) WHERE value = ?2)
          OR EXISTS (SELECT 1 FROM edges WHERE src_id = ?1 AND src_kind = 'page' AND edge_type = 'cites' AND dst_kind = 'memory' AND dst_id = ?2 AND valid_until IS NULL))
         FROM pages WHERE id = ?1",
        libsql::params![page_id, new],
    ).await.map_err(|_| error())?;
    let Some(row) = rows.next().await.map_err(|_| error())? else {
        return Ok(());
    };
    let raw: Option<String> = row.get(0).map_err(|_| error())?;
    let follows = row.get::<i64>(1).map_err(|_| error())? != 0;
    drop(rows);
    if let Some(raw) = raw {
        let mut citations: Vec<wenlan_types::pages::PageCitation> =
            serde_json::from_str(&raw).map_err(|_| error())?;
        let mut rows = conn.query(
            "SELECT version, content FROM memories WHERE source = 'memory' AND source_id = ?1 AND chunk_index = 0 AND pending_revision = 0 AND COALESCE(supersede_mode, '') <> 'evicted'",
            libsql::params![new],
        ).await.map_err(|_| error())?;
        let state = match rows.next().await.map_err(|_| error())? {
            Some(row) => Some((
                row.get::<i64>(0).map_err(|_| error())?,
                super::sentence_history::cited_text_digest(
                    &row.get::<String>(1).map_err(|_| error())?,
                ),
            )),
            None => None,
        };
        drop(rows);
        for citation in &mut citations {
            if citation.locator == old {
                citation.locator = new.to_owned();
                if let Some((version, digest)) = &state {
                    citation.cited_version = Some(*version);
                    citation.cited_digest = Some(digest.clone());
                }
                citation.status = "unevaluated".into();
                citation.checked_by = None;
                citation.words = None;
                citation.disproven = false;
            }
        }
        let citations = serde_json::to_string(&citations).map_err(|_| error())?;
        conn.execute(
            "UPDATE pages SET citations = ?2 WHERE id = ?1",
            libsql::params![page_id, citations],
        )
        .await
        .map_err(|_| error())?;
    }
    if !follows {
        return Ok(());
    }
    super::source_lines::follow_renamed_source_on(conn, page_id, old, new)
        .await
        .map_err(|_| error())?;
    super::citation_provenance::follow_renamed_source_on(conn, page_id, old, new)
        .await
        .map_err(|_| error())?;
    let mut rows = conn
        .query(
            "SELECT COALESCE(authored_content, content) FROM memories
         WHERE source = 'memory' AND source_id = ?1 AND chunk_index = 0 AND pending_revision = 0
           AND COALESCE(supersede_mode, '') <> 'evicted'",
            libsql::params![new],
        )
        .await
        .map_err(|_| error())?;
    let Some(row) = rows.next().await.map_err(|_| error())? else {
        return Ok(());
    };
    let text: String = row.get(0).map_err(|_| error())?;
    drop(rows);
    conn.execute(
        "INSERT INTO app_metadata (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        libsql::params![seen_key(page_id, new), digest(&text)],
    )
    .await
    .map_err(|_| error())?;
    Ok(())
}

/// The corrected memory keeps the pin and the tags of the one it replaces.
/// Whether that one was pinned, for Undo.
async fn keep_pin_and_tags(
    conn: &libsql::Connection,
    old: &str,
    new: &str,
) -> Result<bool, WenlanError> {
    conn.execute(
        "INSERT OR IGNORE INTO document_tags (source, source_id, tag)
         SELECT source, ?2, tag FROM document_tags WHERE source = 'memory' AND source_id = ?1",
        libsql::params![old, new],
    )
    .await
    .map_err(|_| error())?;
    let pinned = conn
        .execute(
            "UPDATE memories SET pinned = 1 WHERE source = 'memory' AND source_id = ?2
             AND EXISTS (SELECT 1 FROM memories WHERE source = 'memory' AND source_id = ?1 AND pinned = 1)",
            libsql::params![old, new],
        )
        .await
        .map_err(|_| error())?;
    Ok(pinned > 0)
}

impl MemoryDB {
    pub(crate) async fn source_correction_seen(
        &self,
        page_id: &str,
        source_id: &str,
    ) -> Result<bool, WenlanError> {
        let conn = self.conn.lock().await;
        seen(&conn, page_id, source_id).await
    }

    pub(crate) async fn correction_source_title(&self, id: &str) -> Result<String, WenlanError> {
        let conn = self.conn.lock().await;
        title(&conn, id).await
    }

    pub(crate) async fn correction_source_kind(
        &self,
        id: &str,
    ) -> Result<Option<String>, WenlanError> {
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT source FROM memories WHERE source_id = ?1 AND pending_revision = 0
             AND COALESCE(supersede_mode, '') <> 'evicted'
             AND (SELECT COUNT(DISTINCT source) FROM memories WHERE source_id = ?1 AND pending_revision = 0) = 1
             LIMIT 1",
                libsql::params![id],
            )
            .await
            .map_err(|_| error())?;
        Ok(match rows.next().await.map_err(|_| error())? {
            Some(row) => Some(row.get(0).map_err(|_| error())?),
            None => None,
        })
    }

    pub(crate) async fn correction_source_detail(
        &self,
        id: &str,
    ) -> Result<Option<super::MemoryItem>, WenlanError> {
        let conn = self.conn.lock().await;
        let mut rows = conn.query(
            "SELECT 1 FROM memories WHERE source_id = ?1 AND COALESCE(supersede_mode, '') = 'evicted' LIMIT 1",
            libsql::params![id],
        ).await.map_err(|_| error())?;
        let forgotten = rows.next().await.map_err(|_| error())?.is_some();
        drop(rows);
        if forgotten {
            return Ok(None);
        }
        Self::memory_detail_on_connection(&conn, id)
            .await
            .map_err(|_| error())
    }

    pub(crate) async fn correction_receipt(
        &self,
        undo_id: &str,
    ) -> Result<Option<Receipt>, WenlanError> {
        let conn = self.conn.lock().await;
        receipt(&conn, undo_id).await
    }

    /// The correction that wrote this memory, if one did.
    pub(crate) async fn correction_that_wrote(
        &self,
        memory_id: &str,
    ) -> Result<Option<Receipt>, WenlanError> {
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT value FROM app_metadata
                 WHERE key GLOB 'source_correction:*' AND instr(value, ?1) > 0",
                libsql::params![memory_id],
            )
            .await
            .map_err(|_| error())?;
        while let Some(row) = rows.next().await.map_err(|_| error())? {
            let raw: String = row.get(0).map_err(|_| error())?;
            let receipt: Receipt = serde_json::from_str(&raw).map_err(|_| error())?;
            if receipt
                .entries
                .iter()
                .any(|entry| entry.new_id == memory_id)
            {
                return Ok(Some(receipt));
            }
        }
        Ok(None)
    }

    /// The pages that cite this page or are based on it.
    pub(crate) async fn pages_using_page(&self, id: &str) -> Result<Vec<PageToCheck>, WenlanError> {
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT p.id, p.title FROM pages p
                 WHERE p.status = 'active' AND COALESCE(p.kind, 'concept') != 'entity'
                   AND p.id IN (
                       SELECT src_id FROM edges WHERE edge_type = 'cites' AND src_kind = 'page'
                          AND dst_kind = 'memory' AND dst_id = ?1 AND valid_until IS NULL
                       UNION SELECT page_id FROM page_basis WHERE basis_page_id = ?1)
                 ORDER BY p.id",
                libsql::params![id],
            )
            .await
            .map_err(|_| error())?;
        let mut pages = Vec::new();
        while let Some(row) = rows.next().await.map_err(|_| error())? {
            pages.push(PageToCheck {
                id: row.get(0).map_err(|_| error())?,
                title: row.get(1).map_err(|_| error())?,
            });
        }
        Ok(pages)
    }

    pub(crate) async fn save_correction_receipt(
        &self,
        receipt: &Receipt,
    ) -> Result<(), WenlanError> {
        let conn = self.conn.lock().await;
        save(&conn, receipt).await
    }

    pub(crate) async fn link_correction(&self, receipt: &mut Receipt) -> Result<bool, WenlanError> {
        let entry = receipt.entries.last().ok_or_else(error)?.clone();
        let pages = receipt.changed_pages();
        let conn = self.conn.lock().await;
        conn.execute("BEGIN", ()).await.map_err(|_| error())?;
        let result = async {
            let sql = format!(
                "SELECT COALESCE(old.authored_content, old.content), COALESCE(new.authored_content, new.content) FROM memories old JOIN memories new ON new.source_id = ?1
                 WHERE old.source_id = ?2 AND old.chunk_index = 0 AND new.chunk_index = 0
                   AND old.source = 'memory' AND new.source = 'memory'
                   AND new.supersedes IS NULL AND old.space IS new.space
                   AND COALESCE(old.semantic_unit, '') <> 'chat_turn'
                   AND COALESCE(old.source_agent, '') NOT IN ('folder', 'obsidian', 'logseq')
                   AND COALESCE(old.confirmed, 0) = ?3 AND old.stability IS ?4 AND old.last_modified = ?5
                   AND (SELECT COUNT(*) FROM memories WHERE source = 'memory' AND source_id = ?2) = 1
                   AND (SELECT COUNT(*) FROM memories WHERE source = 'memory' AND source_id = ?1) = 1
                   AND EXISTS (SELECT 1 FROM memories m WHERE m.source_id = ?2 AND {})
                   AND EXISTS (SELECT 1 FROM memories m WHERE m.source_id = ?1 AND {})",
                super::settled_decisions::stands(), super::settled_decisions::stands(),
            );
            let mut rows = conn.query(&sql, libsql::params![entry.new_id.as_str(), entry.old_id.as_str(), i64::from(entry.confirmed), entry.stability.clone(), entry.last_modified]).await.map_err(|_| error())?;
            let valid = match rows.next().await.map_err(|_| error())? {
                Some(row) => digest(&row.get::<String>(0).map_err(|_| error())?) == entry.old_digest
                    && digest(&row.get::<String>(1).map_err(|_| error())?) == entry.new_digest,
                None => false,
            };
            drop(rows);
            if !valid { return Ok(false); }
            conn.execute("UPDATE memories SET supersedes = ?2 WHERE source = 'memory' AND source_id = ?1", libsql::params![entry.new_id.as_str(), entry.old_id.as_str()]).await.map_err(|_| error())?;
            // Before the old one stops being confirmed, which takes its pin.
            let pinned = keep_pin_and_tags(&conn, &entry.old_id, &entry.new_id).await?;
            receipt.entries.last_mut().ok_or_else(error)?.pinned = pinned;
            super::settled_decisions::finish_replacement(&conn, &entry.new_id, &entry.old_id, chrono::Utc::now().timestamp(), &pages).await.map_err(|_| error())?;
            for page in &pages {
                follow_page(&conn, page, &entry.old_id, &entry.new_id).await?;
            }
            receipt.entries.last_mut().ok_or_else(error)?.state = "done".into();
            save(&conn, receipt).await?;
            Ok(true)
        }.await;
        let result = match result {
            Ok(true) => super::commit_or_rollback(&conn)
                .await
                .map(|_| true)
                .map_err(|_| error()),
            other => {
                let _ = conn.execute("ROLLBACK", ()).await;
                other
            }
        };
        if !matches!(result, Ok(true)) {
            // Taken back in the database, so here too.
            *receipt.entries.last_mut().ok_or_else(error)? = entry;
        }
        result
    }

    pub(crate) async fn cancel_correction_entry(
        &self,
        receipt: &mut Receipt,
    ) -> Result<(), WenlanError> {
        let entry = receipt.entries.last().ok_or_else(error)?.clone();
        let conn = self.conn.lock().await;
        conn.execute("BEGIN", ()).await.map_err(|_| error())?;
        let result = async {
            let mut rows = conn.query("SELECT supersedes, COALESCE(authored_content, content) FROM memories WHERE source = 'memory' AND source_id = ?1 AND chunk_index = 0 AND COALESCE(supersede_mode, '') <> 'evicted'", libsql::params![entry.new_id.as_str()]).await.map_err(|_| error())?;
            let row = rows.next().await.map_err(|_| error())?;
            let safe = match row {
                Some(row) => row.get::<Option<String>>(0).map_err(|_| error())?.is_none() && digest(&row.get::<String>(1).map_err(|_| error())?) == entry.new_digest,
                None => true,
            };
            drop(rows);
            if !safe { return Err(error()); }
            Self::forget_in_transaction(&conn, &entry.new_id, "human", "cancelled a source correction", true).await.map_err(|_| error())?;
            receipt.entries.last_mut().ok_or_else(error)?.state = "undone".into();
            save(&conn, receipt).await
        }.await;
        let result = match result {
            Ok(()) => super::commit_or_rollback(&conn)
                .await
                .map(|_| ())
                .map_err(|_| error()),
            failed => {
                let _ = conn.execute("ROLLBACK", ()).await;
                failed
            }
        };
        if result.is_err() {
            // Undo still has to take the new memory away.
            *receipt.entries.last_mut().ok_or_else(error)? = entry;
        }
        result
    }

    pub(crate) async fn undo_correction(
        &self,
        undo_id: &str,
    ) -> Result<SourceCorrectionUndo, WenlanError> {
        let conn = self.conn.lock().await;
        conn.execute("BEGIN", ()).await.map_err(|_| error())?;
        let result = async {
            let Some(mut receipt) = receipt(&conn, undo_id).await? else { return Ok(SourceCorrectionUndo::default()); };
            let pages = receipt.changed_pages();
            let mut report = SourceCorrectionUndo::default();
            for entry in &mut receipt.entries {
                if entry.state == "undone" { continue; }
                let sql = format!("SELECT m.supersedes, COALESCE(m.authored_content, m.content), ({} AND NOT EXISTS (SELECT 1 FROM memories newer WHERE newer.source = 'memory' AND newer.supersedes = m.source_id AND newer.pending_revision = 0) AND NOT EXISTS (SELECT 1 FROM json_each(CASE WHEN json_valid(m.changelog) THEN m.changelog ELSE '[]' END) c WHERE json_extract(c.value, '$.retirement') = 'forget')) FROM memories m WHERE m.source_id = ?1 AND m.source = 'memory' AND m.chunk_index = 0 AND COALESCE(m.supersede_mode, '') <> 'evicted'", super::settled_decisions::stands());
                let mut rows = conn.query(&sql, libsql::params![entry.new_id.as_str()]).await.map_err(|_| error())?;
                let row = rows.next().await.map_err(|_| error())?;
                let current = match row {
                    Some(row) => Some((row.get::<Option<String>>(0).map_err(|_| error())?, row.get::<String>(1).map_err(|_| error())?, row.get::<i64>(2).map_err(|_| error())? != 0)),
                    None => None,
                };
                drop(rows);
                let linked = current.as_ref().and_then(|v| v.0.as_deref()) == Some(entry.old_id.as_str());
                if entry.state == "started" && current.is_none() {
                    entry.state = "undone".into();
                    continue;
                }
                if !matches!(&current, Some((_, text, true)) if digest(text) == entry.new_digest) || (entry.state == "done" && !linked) {
                    report.left.push(LeftSource { kind: "memory".into(), id: entry.new_id.clone(), title: title(&conn, &entry.new_id).await?, why: LeftReason::ChangedSince });
                    continue;
                }
                let mut old_text = None;
                if linked {
                    let mut rows = conn.query(
                        "SELECT COALESCE(authored_content, content) FROM memories WHERE source = 'memory' AND source_id = ?1 AND chunk_index = 0 AND pending_revision = 0 AND COALESCE(supersede_mode, '') <> 'evicted' AND held_reason IS NULL AND COALESCE(confirmed, 0) = 0 AND stability IS ?2",
                        libsql::params![entry.old_id.as_str(), entry.stability.clone()],
                    ).await.map_err(|_| error())?;
                    let old = match rows.next().await.map_err(|_| error())? {
                        Some(row) => Some(row.get::<String>(0).map_err(|_| error())?),
                        None => None,
                    };
                    drop(rows);
                    old_text = old.filter(|text| digest(text) == entry.old_digest);
                    if old_text.is_none() {
                        report.left.push(LeftSource { kind: "memory".into(), id: entry.new_id.clone(), title: title(&conn, &entry.new_id).await?, why: LeftReason::ChangedSince });
                        continue;
                    }
                    Self::replace_memory_page_dependency_except(&conn, &entry.new_id, &entry.old_id, &pages).await.map_err(|_| error())?;
                    for page in &pages {
                        follow_page(&conn, page, &entry.new_id, &entry.old_id).await?;
                    }
                } else if entry.state != "started" || current.as_ref().and_then(|v| v.0.as_ref()).is_some() {
                    report.left.push(LeftSource { kind: "memory".into(), id: entry.new_id.clone(), title: title(&conn, &entry.new_id).await?, why: LeftReason::ChangedSince });
                    continue;
                }
                Self::forget_in_transaction_except(&conn, &entry.new_id, "human", "undid a source correction", true, &pages).await.map_err(|_| error())?;
                Self::withdraw_suggestions_of(&conn, &entry.new_id).await.map_err(|_| error())?;
                if let (Some(old_text), Some((_, new_text, _))) = (old_text, current) {
                    conn.execute("UPDATE memories SET confirmed = ?2, stability = ?3, last_modified = ?4 WHERE source = 'memory' AND source_id = ?1", libsql::params![entry.old_id.as_str(), i64::from(entry.confirmed), entry.stability.clone(), entry.last_modified]).await.map_err(|_| error())?;
                    // On its own: a memory that is set to unconfirmed loses its pin.
                    conn.execute("UPDATE memories SET pinned = ?2 WHERE source = 'memory' AND source_id = ?1", libsql::params![entry.old_id.as_str(), i64::from(entry.pinned)]).await.map_err(|_| error())?;
                    report.put_back.push(CorrectedSource { kind: "memory".into(), id: entry.old_id.clone(), title: title(&conn, &entry.old_id).await?, was: new_text, now: old_text });
                }
                entry.state = "undone".into();
            }
            save(&conn, &receipt).await?;
            Ok(report)
        }.await;
        if result.is_ok() {
            super::commit_or_rollback(&conn)
                .await
                .map_err(|_| error())?;
        } else {
            let _ = conn.execute("ROLLBACK", ()).await;
        }
        result
    }
}
