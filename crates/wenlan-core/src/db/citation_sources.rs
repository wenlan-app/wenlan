//! Exact source generations used by citation validation and its write fence.
use super::{MemoryDB, UNFILED_SPACE_ID};
use crate::{read_scope::ReadScope, WenlanError};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const MAX_CHUNKS: usize = 10_000;
const MAX_TEXT_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CitationSourceSnapshot {
    pub locator: String,
    pub source: String,
    pub source_id: String,
    pub space: Option<String>,
    pub version: i64,
    pub chunk_count: usize,
    pub fingerprint: String,
    pub text_digest: String,
}

pub struct CitationSource {
    /// The saved title used for navigation. Never generate one from the body.
    title: Option<String>,
    pub snapshot: CitationSourceSnapshot,
    pub source_kind: String,
    pub text: String,
    pub full_text: String,
    /// When the source was last saved, in Unix seconds; 0 when unknown.
    pub(crate) saved_at: i64,
    /// Eligible rows for bounded passage selection in a long saved memory.
    pub(crate) memory_chunks: Vec<String>,
}

#[derive(Serialize)]
struct SourceRow {
    id: String,
    title: String,
    source: String,
    source_id: String,
    space: Option<String>,
    version: i64,
    content_hash: Option<String>,
    chunk_index: i64,
    content: String,
    source_agent: Option<String>,
    last_modified: i64,
}

fn error(error: libsql::Error) -> WenlanError {
    WenlanError::VectorDb(format!("citation source snapshot: {error}"))
}

pub(super) async fn read_on(
    conn: &libsql::Connection,
    locator: &str,
    scope: &ReadScope,
) -> Result<Option<CitationSource>, WenlanError> {
    let (mode, space) = match scope {
        ReadScope::Global => ("global", ""),
        ReadScope::Space(space) => ("space", space.as_str()),
        ReadScope::Uncategorized => ("unfiled", ""),
    };
    // Observe the actual source read, including reads that do not load page prose.
    #[cfg(any(test, feature = "test-query-observer"))]
    super::citation_provenance::record_memory_lookup();
    // The scope is applied in SQL. The count also detects a split document or
    // ambiguous locator without returning any out-of-Space text to the caller.
    let sql = format!(
        "WITH candidates AS (
           SELECT DISTINCT source,source_id FROM memories
           WHERE (source_id=?1 OR (id=?1 AND source!='episode'))
             AND source!='episode' AND COALESCE(pending_revision,0)=0
             AND NOT EXISTS (SELECT 1 FROM memories newer
                 WHERE newer.supersedes=memories.source_id AND newer.pending_revision=0
                   AND newer.source='memory' AND newer.supersede_mode='hide')
         ), all_chunks AS (
           SELECT m.* FROM memories m JOIN candidates c
             ON m.source=c.source AND m.source_id=c.source_id
         )
         SELECT id,source,source_id,space,COALESCE(version,1),content_hash,
                chunk_index,content,source_agent,last_modified,
                (SELECT COUNT(*) FROM all_chunks),title
         FROM all_chunks
         WHERE {live} AND (?2='global' OR (?2='space' AND space=?3)
            OR (?2='unfiled' AND (space IS NULL OR space=?4)))
         ORDER BY source,source_id,chunk_index LIMIT 10001",
        live = super::page_source_chunk_is_live("all_chunks"),
    );
    let mut rows = conn
        .query(
            &sql,
            libsql::params![locator, mode, space, UNFILED_SPACE_ID],
        )
        .await
        .map_err(error)?;
    let mut chunks = Vec::new();
    let mut total = 0;
    let mut bytes = 0usize;
    while let Some(row) = rows.next().await.map_err(error)? {
        total = row.get::<i64>(10).map_err(error)? as usize;
        // Malformed stored values are an explicit source-read refusal. Keep
        // query/row-access failures distinct so callers cannot hide DB errors.
        let content = match row.get_value(7).map_err(error)? {
            libsql::Value::Text(value) => value,
            _ => {
                return Err(WenlanError::Validation(
                    "source_read_refused: malformed stored source content".into(),
                ));
            }
        };
        let content_hash = match row.get_value(5).map_err(error)? {
            libsql::Value::Null => None,
            libsql::Value::Text(value) => Some(value),
            _ => {
                return Err(WenlanError::Validation(
                    "source_read_refused: malformed stored source content hash".into(),
                ));
            }
        };
        bytes = bytes.saturating_add(content.len());
        if bytes > MAX_TEXT_BYTES || chunks.len() >= MAX_CHUNKS {
            return Err(WenlanError::Validation(
                "source_read_refused: source exceeds the complete-read limit; nothing was truncated".into(),
            ));
        }
        chunks.push(SourceRow {
            id: row.get(0).map_err(error)?,
            title: row.get(11).map_err(error)?,
            source: row.get(1).map_err(error)?,
            source_id: row.get(2).map_err(error)?,
            space: row
                .get::<Option<String>>(3)
                .map_err(error)?
                .filter(|s| s != UNFILED_SPACE_ID),
            version: row.get(4).map_err(error)?,
            content_hash,
            chunk_index: row.get(6).map_err(error)?,
            content,
            source_agent: row.get(8).map_err(error)?,
            last_modified: row.get(9).map_err(error)?,
        });
    }
    let Some(first) = chunks.first() else {
        return Ok(None);
    };
    let document = matches!(first.source.as_str(), "file" | "webpage");
    if total != chunks.len()
        || chunks.iter().enumerate().any(|(i, row)| {
            row.source != first.source
                || row.source_id != first.source_id
                || row.space != first.space
                || row.chunk_index != i as i64
                || (document
                    && (row.title != first.title
                        || row.source_agent != first.source_agent
                        || row.version != first.version
                        || row.content_hash != first.content_hash
                        || row.last_modified != first.last_modified))
        })
    {
        return Ok(None);
    }
    let joined_text = chunks
        .iter()
        .map(|row| row.content.as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    let full_text = if first.source_id != locator {
        chunks
            .iter()
            .find(|row| row.id == locator)
            .map(|row| row.content.clone())
            .unwrap_or_default()
    } else {
        joined_text
    };
    let text = if document {
        full_text.clone()
    } else {
        chunks
            .iter()
            .find(|row| row.id == locator)
            .unwrap_or(first)
            .content
            .chars()
            .take(crate::citations::SOURCE_TEXT_CAP)
            .collect()
    };
    let mut snapshot = CitationSourceSnapshot {
        locator: locator.into(),
        source: first.source.clone(),
        source_id: first.source_id.clone(),
        space: first.space.clone(),
        version: chunks.iter().map(|row| row.version).max().unwrap_or(1),
        chunk_count: chunks.len(),
        fingerprint: format!("{:x}", Sha256::digest(serde_json::to_vec(&chunks)?)),
        text_digest: super::sentence_history::cited_text_digest(&full_text),
    };
    super::citation_provenance::stamp_snapshot_on(conn, &mut snapshot).await?;
    Ok(Some(CitationSource {
        saved_at: chunks
            .iter()
            .map(|row| row.last_modified)
            .max()
            .unwrap_or(0),
        title: Some(first.title.clone()),
        source_kind: crate::citations::resolve_page_evidence_source_kind(
            &first.source,
            first.source_agent.as_deref(),
            &first.source_id,
        )
        .into(),
        memory_chunks: if first.source == "memory"
            && (chunks.len() > 1
                || full_text
                    .chars()
                    .nth(crate::citations::SOURCE_TEXT_CAP)
                    .is_some())
        {
            let whole = first.source_id == locator;
            chunks
                .into_iter()
                .filter(|row| whole || row.id == locator)
                .map(|row| row.content)
                .collect()
        } else {
            Vec::new()
        },
        snapshot,
        text,
        full_text,
    }))
}

pub(super) async fn guard_on(
    conn: &libsql::Connection,
    snapshots: &[CitationSourceSnapshot],
) -> Result<(), WenlanError> {
    for expected in snapshots {
        let scope = expected
            .space
            .clone()
            .map(ReadScope::Space)
            .unwrap_or(ReadScope::Uncategorized);
        let current = if expected.source == "page" {
            read_page_on(conn, &expected.locator, &scope).await?
        } else {
            read_on(conn, &expected.locator, &scope).await?
        };
        if current.as_ref().map(|s| &s.snapshot) != Some(expected) {
            return Err(WenlanError::Conflict(
                "source_read_refused: citation source changed after validation; reread exact sources and retry".into(),
            ));
        }
    }
    Ok(())
}

impl MemoryDB {
    pub async fn citation_sources(
        &self,
        locators: &[String],
        scope: &ReadScope,
    ) -> Result<Vec<Option<CitationSource>>, WenlanError> {
        let conn = self.conn.lock().await;
        let mut sources = Vec::with_capacity(locators.len());
        for locator in locators {
            sources.push(read_on(&conn, locator, scope).await?);
        }
        Ok(sources)
    }

    /// Which of `ids` are memories of `scope` that a newer one took the place
    /// of. Their text is no longer read as evidence.
    pub(crate) async fn replaced_sources(
        &self,
        ids: &[String],
        scope: &ReadScope,
    ) -> Result<std::collections::HashSet<String>, WenlanError> {
        let conn = self.conn.lock().await;
        let mut replaced = std::collections::HashSet::new();
        for id in ids {
            let mut rows = conn
                .query(
                    "SELECT old.space FROM memories old
                      WHERE old.source='memory' AND old.source_id=?1
                        AND COALESCE(old.pending_revision,0)=0
                        AND EXISTS (SELECT 1 FROM memories newer
                              WHERE newer.supersedes=old.source_id AND newer.source='memory'
                                AND COALESCE(newer.pending_revision,0)=0)
                      LIMIT 1",
                    libsql::params![id.as_str()],
                )
                .await
                .map_err(error)?;
            if let Some(row) = rows.next().await.map_err(error)? {
                let space: Option<String> = row.get(0).map_err(error)?;
                if scope.matches(space.as_deref()) {
                    replaced.insert(id.clone());
                }
            }
        }
        Ok(replaced)
    }
}

impl MemoryDB {
    pub async fn citation_source_metadata(
        &self,
        locators: &[String],
        scope: &ReadScope,
    ) -> Result<Vec<wenlan_types::MemoryItem>, WenlanError> {
        let conn = self.conn.lock().await;
        let mut items = Vec::new();
        for locator in locators {
            if let Some(item) = metadata_on(&conn, locator, scope).await? {
                items.push(item);
            }
        }
        Ok(items)
    }

    /// A detached marker has no active edge. Only let a reader navigate to
    /// an ordinary memory still visible in their scope. Indexed references
    /// use their own lifecycle-aware resolver.
    pub async fn detached_memory_ids(
        &self,
        page: &wenlan_types::Page,
        scope: &ReadScope,
    ) -> Result<Vec<String>, WenlanError> {
        let mut detached: std::collections::BTreeSet<_> = page
            .citations
            .iter()
            .filter(|c| c.historical && c.source_kind == "memory")
            .map(|c| c.locator.as_str())
            .collect();
        if detached.is_empty() {
            return Ok(Vec::new());
        }
        for edge in self.get_page_sources_scoped(&page.id, scope).await? {
            detached.remove(edge.memory_source_id.as_str());
        }
        let conn = self.conn.lock().await;
        let mut readable = Vec::new();
        for id in detached {
            if navigable_memory_on(&conn, id, scope).await?.is_some() {
                readable.push(id.to_owned());
            }
        }
        Ok(readable)
    }

    /// Preserve every original edge in order. A correction can lead a reader
    /// to the newer memory, but it cannot retroactively support the page.
    pub async fn enrich_page_sources(
        &self,
        page: &super::PageSourceSet,
        links: bool,
    ) -> Result<Vec<wenlan_types::PageSourceWithMemory>, WenlanError> {
        let conn = self.conn.lock().await;
        let mut result = Vec::with_capacity(page.sources.len());
        for source in &page.sources {
            let id = &source.memory_source_id;
            let memory = metadata_on(&conn, id, &page.scope).await?;
            // A link does not turn a memory from elsewhere into evidence.
            // Indexed documents keep their own lifecycle resolver.
            let reference = if links && memory.is_none() {
                navigable_memory_on(&conn, id, &ReadScope::Global)
                    .await?
                    .filter(|item| !page.scope.matches(item.snapshot.space.as_deref()))
                    .and_then(|item| item.title)
                    .map(|title| wenlan_types::LinkedMemory {
                        title: navigation_title(title, id),
                    })
            } else {
                None
            };
            let replacement = if memory.is_none() && reference.is_none() {
                let scope = if links {
                    &ReadScope::Global
                } else {
                    &page.scope
                };
                replacement_on(&conn, id, scope).await?
            } else {
                None
            };
            result.push(wenlan_types::PageSourceWithMemory {
                source: source.clone(),
                memory,
                reference,
                replacement,
            });
        }
        Ok(result)
    }
}

// A navigation hint can be absent without preventing access to the
// rest of the page. Propagate database errors, but never truncate a source.
async fn navigable_memory_on(
    conn: &libsql::Connection,
    locator: &str,
    scope: &ReadScope,
) -> Result<Option<CitationSource>, WenlanError> {
    match read_on(conn, locator, scope).await {
        Ok(Some(source))
            if source.snapshot.source == "memory"
                && source.source_kind == "memory"
                && source.snapshot.source_id == locator =>
        {
            Ok(Some(source))
        }
        Ok(_) | Err(WenlanError::Validation(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

fn navigation_title(title: String, id: &str) -> String {
    if title.trim() == id
        || title.contains("::/")
        || title.contains("::\\")
        || crate::refinery::looks_like_path(&title)
    {
        String::new()
    } else {
        title
    }
}

async fn metadata_on(
    conn: &libsql::Connection,
    locator: &str,
    scope: &ReadScope,
) -> Result<Option<wenlan_types::MemoryItem>, WenlanError> {
    let Some(source) = read_on(conn, locator, scope).await? else {
        return Ok(None);
    };
    let snapshot = source.snapshot;
    let columns =
        MemoryDB::memory_item_columns("title", &super::superseder_archives(scope, "memories"));
    // This is an aggregate, so checking just one chunk (or relying on an
    // empty WHERE producing no row) would still hand out a partial source.
    let sql = format!(
        "SELECT {columns} FROM memories WHERE source=?1 AND source_id=?2
         AND COALESCE(pending_revision,0)=0 AND (space IS ?3 OR (?3 IS NULL AND space=?4))
         HAVING COUNT(*)=?5",
    );
    let mut rows = conn
        .query(
            &sql,
            libsql::params![
                snapshot.source,
                snapshot.source_id,
                snapshot.space,
                UNFILED_SPACE_ID,
                snapshot.chunk_count as i64
            ],
        )
        .await
        .map_err(error)?;
    let Some(row) = rows.next().await.map_err(error)? else {
        return Ok(None);
    };
    let mut item = MemoryDB::memory_item_from_row(&row);
    item.source_id = locator.to_owned();
    Ok(Some(item))
}

/// Only a unique, current, direct correction to an accessible original.
/// Never substitute its text, follow ambiguous branches or surface a
/// correction through an out-of-scope, held or forgotten original.
async fn replacement_on(
    conn: &libsql::Connection,
    locator: &str,
    scope: &ReadScope,
) -> Result<Option<wenlan_types::SourceReplacement>, WenlanError> {
    #[cfg(any(test, feature = "test-query-observer"))]
    super::citation_provenance::record_memory_lookup();
    let mut rows = conn
        .query(
            "SELECT DISTINCT newer.source_id, NULLIF(original.space, ?2)
         FROM memories original JOIN memories newer ON newer.supersedes=original.source_id
         WHERE original.source_id=?1 AND original.source='memory'
           AND newer.source='memory' AND newer.pending_revision=0 AND newer.supersede_mode='hide'
           AND NOT EXISTS (SELECT 1 FROM memories m WHERE m.source_id=?1
             AND (m.source!='memory' OR m.pending_revision!=0 OR m.held_reason IS NOT NULL
                  OR m.supersede_mode='evicted'))
         LIMIT 2",
            libsql::params![locator, UNFILED_SPACE_ID],
        )
        .await
        .map_err(error)?;
    let Some(row) = rows.next().await.map_err(error)? else {
        return Ok(None);
    };
    let id: String = row.get(0).map_err(error)?;
    let space: Option<String> = row.get(1).map_err(error)?;
    if !scope.matches(space.as_deref()) || rows.next().await.map_err(error)?.is_some() {
        return Ok(None);
    }
    drop(rows);
    let next = match metadata_on(conn, &id, scope).await {
        Ok(Some(item)) => item,
        Ok(None) | Err(WenlanError::Validation(_)) => return Ok(None),
        Err(error) => return Err(error),
    };
    if next.is_archived || next.supersedes.as_deref() != Some(locator) {
        return Ok(None);
    }
    Ok(Some(wenlan_types::SourceReplacement {
        title: navigation_title(next.title, &id),
        source_id: id,
    }))
}

async fn read_page_on(
    conn: &libsql::Connection,
    locator: &str,
    scope: &ReadScope,
) -> Result<Option<CitationSource>, WenlanError> {
    let mut rows = conn
        .query(
            "SELECT content,space,version,incarnation FROM pages WHERE id=?1 AND status='active'
         AND NOT EXISTS (SELECT 1 FROM memories WHERE source_id=?1 OR (id=?1 AND source!='episode'))",
            libsql::params![locator],
        )
        .await
        .map_err(error)?;
    let Some(row) = rows.next().await.map_err(error)? else {
        return Ok(None);
    };
    let space: Option<String> = row.get(1).map_err(error)?;
    if !scope.matches(space.as_deref()) {
        return Ok(None);
    }
    let space = space.filter(|space| space != UNFILED_SPACE_ID);
    let text: String = row.get(0).map_err(error)?;
    let version: i64 = row.get(2).map_err(error)?;
    let incarnation: String = row.get(3).map_err(error)?;
    let fingerprint = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&(
            locator,
            &space,
            version,
            incarnation,
            &text
        ))?)
    );
    Ok(Some(CitationSource {
        title: None,
        snapshot: CitationSourceSnapshot {
            locator: locator.into(),
            source: "page".into(),
            source_id: locator.into(),
            space,
            version,
            chunk_count: 1,
            fingerprint,
            text_digest: super::sentence_history::cited_text_digest(&text),
        },
        source_kind: "memory".into(),
        full_text: text.clone(),
        saved_at: 0,
        memory_chunks: Vec::new(),
        text,
    }))
}

impl MemoryDB {
    pub(crate) async fn citation_page_source(
        &self,
        locator: &str,
        scope: &ReadScope,
    ) -> Result<Option<CitationSource>, WenlanError> {
        let conn = self.conn.lock().await;
        read_page_on(&conn, locator, scope).await
    }
}

#[cfg(test)]
#[path = "citation_sources_tests.rs"]
mod tests;
