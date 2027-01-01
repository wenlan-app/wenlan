// SPDX-License-Identifier: Apache-2.0
//! Removals that can be undone, each with its `agent_activity` record written
//! in the same transaction.
//!
//! - A page archive or delete records who asked, the page id, its title and
//!   version ([`PageRemovalAudit`], written by `archive_page_recorded` and
//!   `delete_page_recorded`).
//! - Forgetting a memory retires its rows with `supersede_mode = 'evicted'`
//!   instead of deleting them: every reader already leaves evicted rows out
//!   (`not_self_archived`). The changelog keeps the mode each row had, so
//!   [`MemoryDB::restore_forgotten_memory`] puts it back exactly.

use super::{prefix_upper_bound, MemoryDB};
use crate::error::WenlanError;
use std::collections::HashMap;

/// Who archived or deleted a page, for its `agent_activity` row.
#[derive(Debug, Clone, Copy)]
pub struct PageRemovalAudit<'a> {
    /// The caller's name: the agent name, or `person` for the person in the
    /// app.
    pub agent: &'a str,
    /// The page's title at the time.
    pub title: &'a str,
}

/// What [`MemoryDB::forget_memory`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForgetOutcome {
    /// No memory has this id.
    NotFound,
    /// The memory was forgotten now.
    Forgotten,
    /// The memory had already been forgotten; nothing changed.
    AlreadyForgotten,
}

/// The changelog `retirement` a forget writes, and a restore looks for.
const FORGET_RETIREMENT: &str = "forget";

/// What a replacing save looks at to keep forgotten text forgotten.
#[derive(Clone, Copy)]
pub(super) enum StaysForgotten<'a> {
    /// All parts of one note: ids are this prefix and a number.
    NoteParts(&'a str),
    /// One file under this one id.
    WholeFile(&'a str),
}

/// How much of two parts must be the same text to count as the same part.
const SAME_PART_SHARE: f64 = 0.75;

/// The share of text two parts have in common, counted in runs of three
/// letters, so it works without spaces between words too.
fn same_text_share(a: &str, b: &str) -> f64 {
    if a == b {
        return 1.0;
    }
    let runs = |text: &str| {
        let letters: Vec<char> = text
            .chars()
            .flat_map(char::to_lowercase)
            .filter(|c| c.is_alphanumeric())
            .collect();
        let mut counts: HashMap<[char; 3], usize> = HashMap::new();
        for run in letters.windows(3) {
            *counts.entry([run[0], run[1], run[2]]).or_default() += 1;
        }
        counts
    };
    let (a, b) = (runs(a), runs(b));
    let total = a.values().sum::<usize>() + b.values().sum::<usize>();
    let common: usize = a
        .iter()
        .map(|(run, n)| *n.min(b.get(run).unwrap_or(&0)))
        .sum();
    2.0 * common as f64 / total.max(1) as f64
}

struct ForgetRow {
    id: String,
    version: i64,
    changelog: Vec<serde_json::Value>,
    mode: Option<String>,
    held: bool,
}

fn db_err(context: &str) -> impl Fn(libsql::Error) -> WenlanError + '_ {
    move |e| WenlanError::VectorDb(format!("{context}: {e}"))
}

/// Why an AI tool may not change a memory on hold: only the person decides it.
pub const HELD_NEEDS_PERSON: &str =
    "Only you can decide a held memory. Ask to decide here, or run `wenlan memories decide` in your own terminal.";

impl MemoryDB {
    pub(super) async fn migrate_180_forgotten_parts(
        &self,
        prior_version: i64,
    ) -> Result<(), WenlanError> {
        self.backup_before_migration(180, prior_version).await?;
        let conn = self.conn.lock().await;
        // A library can run this step again, and SQLite has no ADD COLUMN IF NOT EXISTS.
        let exists = conn
            .query(
                "SELECT 1 FROM pragma_table_info('agent_activity')
                 WHERE name = 'forgotten_part_fingerprint'",
                (),
            )
            .await
            .map_err(db_err("migration 180"))?
            .next()
            .await
            .map_err(db_err("migration 180"))?
            .is_some();
        if !exists {
            conn.execute(
                "ALTER TABLE agent_activity ADD COLUMN forgotten_part_fingerprint TEXT",
                (),
            )
            .await
            .map_err(db_err("migration 180"))?;
        }
        conn.execute("PRAGMA user_version = 180", ())
            .await
            .map_err(db_err("migration 180"))?;
        Ok(())
    }

    pub(super) async fn clear_absent_part_fingerprint(
        conn: &libsql::Connection,
        source_id: &str,
    ) -> Result<(), WenlanError> {
        conn.execute(
            "UPDATE agent_activity SET forgotten_part_fingerprint = NULL
             WHERE action = 'forget' AND instr(',' || memory_ids || ',', ',' || ?1 || ',') > 0
             AND NOT EXISTS (SELECT 1 FROM memories WHERE source = 'memory' AND source_id = ?1)",
            libsql::params![source_id],
        )
        .await
        .map_err(db_err("clear absent forgotten part"))?;
        Ok(())
    }

    /// Whether a source has a row whose latest retirement is a person's forget.
    pub(crate) async fn import_source_is_forgotten(
        &self,
        source_id: &str,
    ) -> Result<bool, WenlanError> {
        let conn = self.conn.lock().await;
        Self::import_source_is_forgotten_on(&conn, source_id).await
    }

    /// Every stored message of an imported chat as (row id, place, text), also
    /// of one Wenlan tidied away or the person forgot, so that an import never
    /// takes a stored message for a new one. Only for that comparison.
    pub(crate) async fn stored_rows(
        &self,
        source_id: &str,
    ) -> Result<Vec<(String, i64, String)>, WenlanError> {
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT id, chunk_index, content FROM memories
                 WHERE source = 'memory' AND source_id = ?1 ORDER BY chunk_index",
                libsql::params![source_id],
            )
            .await
            .map_err(db_err("read stored import"))?;
        let mut stored = Vec::new();
        while let Some(row) = rows
            .next()
            .await
            .map_err(db_err("read stored import row"))?
        {
            stored.push((
                row.get(0).map_err(db_err("stored import id"))?,
                row.get(1).map_err(db_err("stored import place"))?,
                row.get(2).map_err(db_err("stored import text"))?,
            ));
        }
        Ok(stored)
    }

    /// A file, or a part of one, is no longer there: its rows go. What a person
    /// forgot stays as it is, so it stays forgotten, and can still be restored,
    /// when the file comes back.
    pub async fn source_went_away(&self, source_id: &str) -> Result<(), WenlanError> {
        if self.import_source_is_forgotten(source_id).await? {
            return Ok(());
        }
        self.delete_by_source_id("memory", source_id).await
    }

    pub(super) async fn import_source_is_forgotten_on(
        conn: &libsql::Connection,
        source_id: &str,
    ) -> Result<bool, WenlanError> {
        let mut rows = conn
            .query(
                "SELECT 1 FROM memories WHERE source = 'memory' AND source_id = ?1
             AND supersede_mode = 'evicted' AND json_valid(changelog)
             AND json_extract(changelog, '$[#-1].retirement') = 'forget' LIMIT 1",
                libsql::params![source_id],
            )
            .await
            .map_err(db_err("read forgotten import"))?;
        Ok(rows
            .next()
            .await
            .map_err(db_err("read forgotten import row"))?
            .is_some())
    }

    /// Which of the `incoming` texts (by id) the person already forgot, each
    /// with the changelog a restore needs, and the ids stored now. A note's
    /// parts pair up one to one with the stored parts they are most like, so
    /// one forgotten part never hides two.
    pub(super) async fn parts_that_stay_forgotten(
        conn: &libsql::Connection,
        stays: StaysForgotten<'_>,
        incoming: &HashMap<&str, String>,
    ) -> Result<(Vec<(String, String)>, Vec<String>), WenlanError> {
        let (StaysForgotten::NoteParts(first) | StaysForgotten::WholeFile(first)) = stays;
        let mut rows = conn
            .query(
                "SELECT source_id, CAST(content AS BLOB), \
                        CASE WHEN supersede_mode = 'evicted' AND json_valid(changelog) \
                              AND json_extract(changelog, '$[#-1].retirement') = ?3 \
                             THEN changelog END \
                 FROM memories \
                 WHERE source = 'memory' AND source_id >= ?1 \
                   AND (?2 IS NULL OR source_id < ?2) \
                 ORDER BY source_id, chunk_index",
                libsql::params![first, prefix_upper_bound(first), FORGET_RETIREMENT],
            )
            .await
            .map_err(db_err("read stored parts"))?;
        let mut stored: HashMap<String, (String, Option<String>)> = HashMap::new();
        while let Some(row) = rows.next().await.map_err(db_err("read stored part"))? {
            let id: String = row.get(0).map_err(db_err("stored part id"))?;
            let ours = match stays {
                StaysForgotten::WholeFile(file) => id == file,
                StaysForgotten::NoteParts(prefix) => id
                    .strip_prefix(prefix)
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())),
            };
            if !ours {
                continue;
            }
            let part = stored.entry(id).or_default();
            // As bytes: reading damaged text as a string panics.
            let text: Vec<u8> = row.get(1).map_err(db_err("stored part text"))?;
            part.0.push_str(&String::from_utf8_lossy(&text));
            if let Some(changelog) = row.get(2).map_err(db_err("stored part changelog"))? {
                part.1 = Some(changelog);
            }
        }
        drop(rows);
        let mut forgotten = Vec::new();
        let mut new_left: Vec<_> = incoming.iter().collect();
        let mut old_left: Vec<_> = stored.iter().collect();
        if stored.values().any(|(_, changelog)| changelog.is_some()) {
            // Unchanged parts pair up first, so only edited ones are compared.
            for exact in [true, false] {
                if old_left
                    .iter()
                    .all(|(_, (_, changelog))| changelog.is_none())
                {
                    break;
                }
                let mut pairs = Vec::new();
                for (id, text) in &new_left {
                    // Text most like a live part is that part's, even when that
                    // one is already paired: hiding what nobody forgot is the
                    // worse mistake.
                    let nearest_live = if exact || matches!(stays, StaysForgotten::WholeFile(_)) {
                        0.0
                    } else {
                        let live = stored.values().filter(|(_, changelog)| changelog.is_none());
                        live.map(|(old, _)| same_text_share(text, old))
                            .fold(0.0, f64::max)
                    };
                    for (old_id, (old, changelog)) in &old_left {
                        let share = match stays {
                            StaysForgotten::WholeFile(_) => 1.0,
                            StaysForgotten::NoteParts(_) if *text == old => 1.0,
                            StaysForgotten::NoteParts(_) if exact => continue,
                            StaysForgotten::NoteParts(_) => same_text_share(text, old),
                        };
                        let live_is_nearer = changelog.is_some() && nearest_live > share;
                        if share >= SAME_PART_SHARE && !live_is_nearer {
                            pairs.push((share, **id, *old_id, changelog));
                        }
                    }
                }
                // Most alike first; on a tie the live part, then the same place.
                pairs.sort_by(|a, b| {
                    let rank = |p: &(f64, &str, &String, &Option<String>)| {
                        (p.3.is_some(), p.1 != p.2.as_str())
                    };
                    b.0.total_cmp(&a.0)
                        .then_with(|| rank(a).cmp(&rank(b)))
                        .then_with(|| (a.1, a.2).cmp(&(b.1, b.2)))
                });
                for (_, id, old_id, changelog) in pairs {
                    let (Some(new), Some(old)) = (
                        new_left.iter().position(|(left, _)| **left == id),
                        old_left.iter().position(|(left, _)| *left == old_id),
                    ) else {
                        continue;
                    };
                    new_left.swap_remove(new);
                    old_left.swap_remove(old);
                    if let Some(changelog) = changelog {
                        forgotten.push((id.to_string(), changelog.clone()));
                    }
                }
            }
        }
        if let StaysForgotten::NoteParts(prefix) = stays {
            const THIS_NOTE: &str = "action = 'forget' AND substr(memory_ids, 1, length(?1)) = ?1 \
                 AND substr(memory_ids, length(?1) + 1) <> '' \
                 AND substr(memory_ids, length(?1) + 1) NOT GLOB '*[^0-9]*'";
            // A part that leaves the note leaves its fingerprint on its forget
            // event. Without an event the mark is lost, but the note still syncs.
            for (id, (text, changelog)) in &old_left {
                let at = changelog
                    .as_deref()
                    .and_then(|log| serde_json::from_str::<Vec<serde_json::Value>>(log).ok())
                    .and_then(|log| log.last()?.get("at")?.as_i64());
                let Some(at) = at else { continue };
                conn.execute(
                    &format!(
                        "UPDATE agent_activity SET forgotten_part_fingerprint = ?2 WHERE id = ( \
                             SELECT id FROM agent_activity WHERE {THIS_NOTE} AND timestamp = ?3 \
                             AND forgotten_part_fingerprint IS NULL \
                             ORDER BY (memory_ids = ?4) DESC, id DESC LIMIT 1)"
                    ),
                    libsql::params![
                        prefix,
                        crate::sources::directory::sha256_hex(text.as_bytes()),
                        at,
                        id.as_str()
                    ],
                )
                .await
                .map_err(db_err("save forgotten part fingerprint"))?;
            }
            let mut events = conn
                .query(
                    &format!(
                        "SELECT id, timestamp, forgotten_part_fingerprint FROM agent_activity \
                         WHERE {THIS_NOTE} AND forgotten_part_fingerprint IS NOT NULL \
                         ORDER BY timestamp DESC, id DESC"
                    ),
                    libsql::params![prefix],
                )
                .await
                .map_err(db_err("read forgotten part fingerprints"))?;
            let mut absent: Vec<(i64, i64, String)> = Vec::new();
            while let Some(event) = events
                .next()
                .await
                .map_err(db_err("read forgotten part event"))?
            {
                absent.push((
                    event.get(0).map_err(db_err("forgotten part event id"))?,
                    event.get(1).map_err(db_err("forgotten part event time"))?,
                    event.get(2).map_err(db_err("forgotten part fingerprint"))?,
                ));
            }
            drop(events);
            if !absent.is_empty() {
                new_left.sort();
                for (id, text) in new_left {
                    let is_live = stored
                        .values()
                        .any(|(old, changelog)| changelog.is_none() && old == text);
                    let fingerprint = crate::sources::directory::sha256_hex(text.as_bytes());
                    let Some(at) = absent.iter().position(|(_, _, one)| *one == fingerprint) else {
                        continue;
                    };
                    if is_live {
                        continue;
                    }
                    let (event_id, forgotten_at, _) = absent.remove(at);
                    let changelog = serde_json::json!([{
                        "at": forgotten_at,
                        "retirement": FORGET_RETIREMENT,
                        "previous_supersede_mode": null,
                    }]);
                    forgotten.push((id.to_string(), changelog.to_string()));
                    conn.execute(
                        "UPDATE agent_activity SET forgotten_part_fingerprint = NULL WHERE id = ?1",
                        libsql::params![event_id],
                    )
                    .await
                    .map_err(db_err("clear forgotten part fingerprint"))?;
                }
            }
        }
        Ok((forgotten, stored.into_keys().collect()))
    }

    /// Count the same current memories as the held list, without loading their text.
    pub async fn held_memory_count(&self) -> Result<usize, WenlanError> {
        let sql = format!(
            "SELECT COUNT(DISTINCT source_id) FROM memories
             WHERE source = 'memory' AND held_reason IS NOT NULL AND pending_revision = 0
               AND COALESCE(supersede_mode, '') <> 'evicted' AND {}",
            super::not_hidden_by_superseder(&super::ReadScope::Global, "memories"),
        );
        let conn = self.conn.lock().await;
        let mut rows = conn.query(&sql, ()).await.map_err(db_err("count holds"))?;
        let row = rows
            .next()
            .await
            .map_err(db_err("count holds"))?
            .ok_or_else(|| WenlanError::VectorDb("Missing held memory count".into()))?;
        Ok(row.get::<i64>(0).map_err(db_err("count holds"))? as usize)
    }

    /// The memories on hold whose words match `query`, best match first, each
    /// with why it is held (UX-MEM-7). For the person's own search only: no
    /// AI tool is given a held memory, so no reader an AI tool reaches calls
    /// this. A keyword match, never a nearest neighbour, so a held memory
    /// only shows up when it says what was searched for. Scores run from 1
    /// down by rank, as a normalised hybrid search's do.
    pub async fn search_held_memories(
        &self,
        query: &str,
        limit: usize,
        scope: &super::ReadScope,
    ) -> Result<Vec<wenlan_types::SearchResult>, WenlanError> {
        use crate::retrieval::fts_query::{build_relaxed_or, sanitize_fts_query, stopwords};
        if limit == 0 || query.trim().is_empty() {
            return Ok(Vec::new());
        }
        let mut conditions = Vec::new();
        let mut values = Vec::new();
        super::push_read_scope_filter_folded(scope, "c.space", &mut conditions, &mut values);
        let scope_sql: String = conditions
            .iter()
            .enumerate()
            .map(|(i, c)| format!(" AND {}", c.replacen('?', &format!("?{}", i + 3), 1)))
            .collect();
        let sql = format!(
            "SELECT c.id, c.content, c.source, c.source_id, c.title, c.summary, c.url,
                    c.chunk_index, c.last_modified, c.chunk_type, c.language, c.byte_start,
                    c.byte_end, c.semantic_unit, c.memory_type, c.space, c.source_agent,
                    c.confidence, c.confirmed, c.stability, c.supersedes,
                    c.entity_id, c.quality, c.is_recap, c.supersede_mode,
                    c.structured_fields, c.retrieval_cue, c.source_text,
                    c.version, c.pending_revision,
                    fts.rank,
                    c.importance, c.event_date, c.content_hash, c.held_reason
             FROM memories_fts fts
             JOIN memories c ON fts.rowid = c.rowid
             WHERE memories_fts MATCH ?1 AND c.source = 'memory'
               AND c.held_reason IS NOT NULL AND c.pending_revision = 0
               AND {} AND {}{scope_sql}
             ORDER BY fts.rank
             LIMIT ?2",
            super::not_self_archived("c"),
            super::not_hidden_by_superseder(scope, "c"),
        );
        let mut queries = vec![sanitize_fts_query(query)];
        if let Some(or) = build_relaxed_or(query, stopwords()) {
            queries.push(or);
        }
        let conn = self.conn.lock().await;
        let mut out: Vec<wenlan_types::SearchResult> = Vec::new();
        for fts in queries.into_iter().filter(|q| !q.trim().is_empty()) {
            let mut params = vec![
                libsql::Value::Text(fts),
                libsql::Value::Integer((limit * 3) as i64),
            ];
            params.extend(values.clone());
            let mut rows = match conn.query(&sql, params).await {
                Ok(rows) => rows,
                Err(error) => {
                    log::warn!("[memory_db] held search failed: {error}");
                    continue;
                }
            };
            // FTS5 reports a query it cannot parse on the first row, not
            // when the query is prepared: a failed lookup ends this query's
            // rows, as in the normal keyword search, never the search.
            loop {
                let row = match rows.next().await {
                    Ok(Some(row)) => row,
                    Ok(None) => break,
                    Err(error) => {
                        log::warn!("[memory_db] held search row scan aborted: {error}");
                        break;
                    }
                };
                let Ok(mut hit) = Self::row_to_search_result(&row, 0.0) else {
                    continue;
                };
                if out.iter().any(|h| h.source_id == hit.source_id) {
                    continue;
                }
                hit.on_hold = row.get::<Option<String>>(34).unwrap_or(None);
                out.push(hit);
            }
            if !out.is_empty() {
                break;
            }
        }
        out.truncate(limit);
        for (rank, hit) in out.iter_mut().enumerate() {
            hit.score = 1.0 / (rank as f32 + 1.0);
            hit.raw_score = hit.score;
        }
        Ok(out)
    }

    pub async fn hold_memory(
        &self,
        source_id: &str,
        reason: &str,
        at: i64,
    ) -> Result<(), WenlanError> {
        self.change_hold(source_id, Some(reason), at, None)
            .await
            .map(|_| ())
    }

    pub async fn release_hold(&self, source_id: &str) -> Result<bool, WenlanError> {
        self.change_hold(source_id, None, chrono::Utc::now().timestamp(), None)
            .await
    }

    /// How often this memory was put on hold or released at or after `since`:
    /// each marks the pages written from it, and changes none of its words.
    pub(crate) async fn holds_changed_since(
        &self,
        source_id: &str,
        since: i64,
    ) -> Result<i64, WenlanError> {
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT COUNT(*) FROM memories m, json_each(COALESCE(NULLIF(m.changelog, ''), '[]')) c
                  WHERE m.source = 'memory' AND m.source_id = ?1 AND m.chunk_index = 0
                    AND json_extract(c.value, '$.retirement') IN ('hold', 'release')
                    AND json_extract(c.value, '$.at') >= ?2",
                libsql::params![source_id, since],
            )
            .await
            .map_err(db_err("holds changed"))?;
        match rows.next().await.map_err(db_err("holds changed row"))? {
            Some(row) => row.get(0).map_err(db_err("holds changed count")),
            None => Ok(0),
        }
    }

    /// A point `from`'s note held and `to`'s note holds too, once `from`
    /// is undone: a reason that names `from` names `to` instead, without
    /// `from`'s words. Any other reason, and the hold itself, stay.
    pub async fn rename_hold_reason(
        &self,
        source_id: &str,
        from: crate::ai_memory_import::MemoryTool,
        to: crate::ai_memory_import::MemoryTool,
    ) -> Result<(), WenlanError> {
        let named = from.conflict_reason(None);
        let prefix = named.trim_end_matches('.');
        let conn = self.conn.lock().await;
        conn.execute(
            "UPDATE memories SET held_reason = ?1
              WHERE source = 'memory' AND source_id = ?2 AND held_reason IS NOT NULL
                AND substr(held_reason, 1, length(?3)) = ?3",
            libsql::params![to.conflict_reason(None), source_id, prefix],
        )
        .await
        .map_err(db_err("hold reason"))?;
        Ok(())
    }

    /// Record the conflict and hold the point in the same transaction.
    pub async fn hold_ai_memory_conflict(
        &self,
        key: &str,
        file: &str,
        source_id: &str,
        reason: &str,
        at: i64,
    ) -> Result<(), WenlanError> {
        let value = super::ai_memory_import::conflict_ledger_value(file, source_id)?;
        self.change_hold(source_id, Some(reason), at, Some((key, &value)))
            .await
            .map(|_| ())
    }

    async fn change_hold(
        &self,
        source_id: &str,
        reason: Option<&str>,
        at: i64,
        ledger: Option<(&str, &str)>,
    ) -> Result<bool, WenlanError> {
        let conn = self.conn.lock().await;
        conn.execute("BEGIN", ())
            .await
            .map_err(db_err("hold begin"))?;
        let result = async {
            let mut changed = false;
            let rows = Self::forget_rows(&conn, source_id).await?;
            if ledger.is_some() {
                // A candidate belongs to its own Space even when the import is global.
                // Any non-global scope applies the correlated same-Space predicate.
                let scope = super::ReadScope::Uncategorized;
                // The person's own yes on a kind only they can confirm (a
                // preference, tool problem or lesson) stands over a tool's
                // note, and a conversation turn has no confirm to settle a
                // hold with: neither is held (the conflict is only recorded).
                let sql = format!("SELECT 1 FROM memories m WHERE m.source = 'memory' AND m.source_id = ?1 AND m.pending_revision = 0 AND NOT (COALESCE(m.confirmed, 0) = 1 AND COALESCE(m.memory_type, '') IN ('preference', 'gotcha', 'lesson')) AND COALESCE(m.semantic_unit, '') <> 'chat_turn' AND {} AND {} AND NOT {} LIMIT 1", super::not_self_archived("m"), super::not_hidden_by_superseder(&scope, "m"), super::superseder_archives(&scope, "m"));
                let mut current = conn.query(&sql, libsql::params![source_id]).await.map_err(db_err("hold current lookup"))?;
                if current.next().await.map_err(db_err("hold current row"))?.is_none() {
                    return Err(WenlanError::NotFound(format!("No point to hold: {source_id}")));
                }
            }
            let found = !rows.is_empty();
            for mut row in rows {
                let mut existing = conn.query("SELECT held_reason FROM memories WHERE id = ?1", libsql::params![row.id.as_str()]).await.map_err(db_err("hold lookup"))?;
                let old = match existing.next().await.map_err(db_err("hold lookup row"))? { Some(r) => r.get::<Option<String>>(0).unwrap_or(None), None => None };
                if old.as_deref() == reason { continue; }
                if row.mode.as_deref() == Some("evicted") {
                    // A forgotten row keeps its forget as the last change, so
                    // its Undo still works: only the hold itself follows.
                    conn.execute("UPDATE memories SET held_reason = ?1, held_at = ?2 WHERE id = ?3", libsql::params![reason, reason.map(|_| at), row.id.as_str()]).await.map_err(db_err("hold update"))?;
                    continue;
                }
                let version = row.version + 1;
                row.changelog.push(serde_json::json!({"version": version, "at": at, "delta": if reason.is_some() { "Put on hold" } else { "Hold released" }, "retirement": if reason.is_some() { "hold" } else { "release" }}));
                let changelog = serde_json::to_string(&row.changelog).map_err(|e| WenlanError::VectorDb(e.to_string()))?;
                conn.execute("UPDATE memories SET held_reason = ?1, held_at = ?2, version = ?3, changelog = ?4 WHERE id = ?5", libsql::params![reason, reason.map(|_| at), version, changelog, row.id.as_str()]).await.map_err(db_err("hold update"))?;
                changed = true;
            }
            if changed {
                Self::mark_pages_depending_on_memory_source(&conn, "memory", source_id).await?;
            }
            if let Some((key, value)) = ledger {
                if !found {
                    return Err(WenlanError::NotFound(format!("No point to hold: {source_id}")));
                }
                conn.execute(
                    "INSERT INTO source_sync_state (source_id, file_path, mtime_ns, content_hash, last_synced_at)
                     VALUES (?1, ?2, 0, ?3, ?4)
                     ON CONFLICT(source_id, file_path) DO UPDATE SET mtime_ns = excluded.mtime_ns,
                     content_hash = excluded.content_hash, last_synced_at = excluded.last_synced_at",
                    libsql::params![super::ai_memory_import::LEDGER, key, value, at],
                ).await.map_err(db_err("hold ledger"))?;
            }
            Ok(changed)
        }.await;
        Self::finish_removal_transaction(&conn, result, "hold").await
    }

    /// Forget memory `source_id` so that it can be restored: its rows leave
    /// search, lists and page compiles, the Pages built from it are marked to
    /// rebuild, and one `forget` row naming `agent` is written to
    /// `agent_activity` with `detail`. Repeat observations are removed.
    pub async fn forget_memory(
        &self,
        source_id: &str,
        agent: &str,
        detail: &str,
    ) -> Result<ForgetOutcome, WenlanError> {
        self.forget_memory_by_caller(source_id, agent, detail, true)
            .await
    }

    pub async fn forget_memory_by_caller(
        &self,
        source_id: &str,
        agent: &str,
        detail: &str,
        person: bool,
    ) -> Result<ForgetOutcome, WenlanError> {
        let conn = self.conn.lock().await;
        conn.execute("BEGIN", ())
            .await
            .map_err(db_err("forget_memory begin"))?;
        let result = Self::forget_in_transaction(&conn, source_id, agent, detail, person).await;
        let outcome = Self::finish_removal_transaction(&conn, result, "forget_memory").await;
        match &outcome {
            Ok(ForgetOutcome::Forgotten) => {
                log::info!("[forget] memory {source_id} forgotten by {agent}");
            }
            Ok(_) => {}
            Err(error) => log::warn!("[forget] memory {source_id} by {agent} failed: {error}"),
        }
        outcome
    }

    /// [`Self::forget_memory_by_caller`] inside a transaction the caller holds.
    pub(super) async fn forget_in_transaction(
        conn: &libsql::Connection,
        source_id: &str,
        agent: &str,
        detail: &str,
        person: bool,
    ) -> Result<ForgetOutcome, WenlanError> {
        Self::forget_in_transaction_except(conn, source_id, agent, detail, person, &[]).await
    }

    pub(super) async fn forget_in_transaction_except(
        conn: &libsql::Connection,
        source_id: &str,
        agent: &str,
        detail: &str,
        person: bool,
        excluded_pages: &[String],
    ) -> Result<ForgetOutcome, WenlanError> {
        let rows = Self::forget_rows(conn, source_id).await?;
        if !person && rows.iter().any(|row| row.held) {
            return Err(WenlanError::Conflict(HELD_NEEDS_PERSON.into()));
        }
        if rows.is_empty() {
            return Ok(ForgetOutcome::NotFound);
        }
        let live: Vec<ForgetRow> = rows
            .into_iter()
            .filter(|row| row.mode.as_deref() != Some("evicted"))
            .collect();
        if live.is_empty() {
            return Ok(ForgetOutcome::AlreadyForgotten);
        }
        conn.execute(
            "DELETE FROM preference_seen_again WHERE memory_id = ?1",
            libsql::params![source_id],
        )
        .await
        .map_err(db_err("forget_memory repeats"))?;
        let now = chrono::Utc::now().timestamp();
        for mut row in live {
            let version = row.version + 1;
            row.changelog.push(serde_json::json!({
                "version": version,
                "at": now,
                "delta": "Forgotten; restore brings it back",
                "source_agent": agent,
                "previous_supersede_mode": row.mode,
                "retirement": FORGET_RETIREMENT,
            }));
            let changelog = serde_json::to_string(&row.changelog)
                .map_err(|e| WenlanError::VectorDb(format!("forget changelog: {e}")))?;
            conn.execute(
                "UPDATE memories SET supersede_mode = 'evicted', version = ?1, changelog = ?2 \
                 WHERE id = ?3",
                libsql::params![version, changelog, row.id.as_str()],
            )
            .await
            .map_err(db_err("forget_memory row"))?;
        }
        Self::mark_pages_depending_on_memory_sources_except(
            conn,
            &[("memory".to_string(), source_id.to_string())],
            excluded_pages,
        )
        .await?;

        Self::log_agent_activity_on_connection(
            conn,
            agent,
            "forget",
            std::slice::from_ref(&source_id.to_string()),
            None,
            detail,
            now,
        )
        .await
        .map_err(db_err("forget_memory activity"))?;
        Ok(ForgetOutcome::Forgotten)
    }

    /// Put back memory `source_id` after [`Self::forget_memory`]: each row
    /// forgotten that way gets the mode it had back, the Pages built from it
    /// are marked to rebuild, and a `memory_restore` row naming `agent` is
    /// written. Rows evicted for any other reason stay evicted. Returns
    /// whether anything was restored.
    pub async fn restore_forgotten_memory(
        &self,
        source_id: &str,
        agent: &str,
    ) -> Result<bool, WenlanError> {
        self.undo_forgetting(source_id, agent, None).await
    }

    /// The version forgetting `source_id` gave it, which names that one
    /// forgetting. `None` when it is not forgotten.
    pub async fn forgotten_version(&self, source_id: &str) -> Result<Option<i64>, WenlanError> {
        let conn = self.conn.lock().await;
        Ok(Self::newest_forgotten(
            &Self::forget_rows(&conn, source_id).await?,
        ))
    }

    fn newest_forgotten(rows: &[ForgetRow]) -> Option<i64> {
        rows.iter()
            .filter(|row| row.mode.as_deref() == Some("evicted"))
            .map(|row| row.version)
            .max()
    }

    /// [`Self::restore_forgotten_memory`], refused as a conflict when the
    /// memory was forgotten again after `forgotten_version`.
    pub async fn undo_forgetting(
        &self,
        source_id: &str,
        agent: &str,
        forgotten_version: Option<i64>,
    ) -> Result<bool, WenlanError> {
        let conn = self.conn.lock().await;
        conn.execute("BEGIN", ())
            .await
            .map_err(db_err("restore_forgotten_memory begin"))?;
        let result = async {
            let now = chrono::Utc::now().timestamp();
            let mut restored = false;
            let rows = Self::forget_rows(&conn, source_id).await?;
            Self::clear_absent_part_fingerprint(&conn, source_id).await?;
            if let (Some(asked), Some(now)) = (forgotten_version, Self::newest_forgotten(&rows)) {
                if asked != now {
                    return Err(WenlanError::Conflict(
                        "this memory was forgotten again since".into(),
                    ));
                }
            }
            for mut row in rows {
                if row.mode.as_deref() != Some("evicted") {
                    continue;
                }
                let Some(last) = row.changelog.last() else {
                    continue;
                };
                if last.get("retirement").and_then(serde_json::Value::as_str)
                    != Some(FORGET_RETIREMENT)
                {
                    continue;
                }
                let previous = last
                    .get("previous_supersede_mode")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string);
                let version = row.version + 1;
                row.changelog.push(serde_json::json!({
                    "version": version,
                    "at": now,
                    "delta": "Restored after it was forgotten",
                    "source_agent": agent,
                    "retirement": null,
                    "restored_from": FORGET_RETIREMENT,
                }));
                let changelog = serde_json::to_string(&row.changelog)
                    .map_err(|e| WenlanError::VectorDb(format!("restore changelog: {e}")))?;
                conn.execute(
                    "UPDATE memories SET supersede_mode = ?1, version = ?2, changelog = ?3 \
                     WHERE id = ?4 AND supersede_mode = 'evicted'",
                    libsql::params![previous, version, changelog, row.id.as_str()],
                )
                .await
                .map_err(db_err("restore_forgotten_memory row"))?;
                restored = true;
            }
            if restored {
                Self::mark_pages_depending_on_memory_source(&conn, "memory", source_id).await?;
                Self::log_agent_activity_on_connection(
                    &conn,
                    agent,
                    "memory_restore",
                    std::slice::from_ref(&source_id.to_string()),
                    None,
                    "restored a forgotten memory",
                    now,
                )
                .await
                .map_err(db_err("restore_forgotten_memory activity"))?;
            }
            Ok(restored)
        }
        .await;
        Self::finish_removal_transaction(&conn, result, "restore_forgotten_memory").await
    }

    /// The earlier versions of memory `source_id` that library sync made,
    /// which are forgotten, restored and deleted with it.
    pub(super) async fn earlier_memory_ids(
        conn: &libsql::Connection,
        source_id: &str,
    ) -> Result<Vec<String>, WenlanError> {
        let sql = format!(
            "WITH RECURSIVE earlier(id) AS ( \
                 SELECT ?1 UNION \
                 SELECT m.supersedes FROM memories m JOIN earlier ON m.source_id = earlier.id \
                 WHERE m.source = 'memory' AND m.supersedes GLOB '{}*') \
             SELECT id FROM earlier WHERE id <> ?1",
            super::EARLIER_MEMORY_PREFIX
        );
        let mut rows = conn
            .query(&sql, libsql::params![source_id])
            .await
            .map_err(db_err("earlier memories"))?;
        let mut out = Vec::new();
        while let Some(row) = rows.next().await.map_err(db_err("earlier memory"))? {
            out.push(row.get::<String>(0).map_err(db_err("earlier memory id"))?);
        }
        Ok(out)
    }

    /// The rows of memory `source_id` and of its earlier versions.
    async fn forget_rows(
        conn: &libsql::Connection,
        source_id: &str,
    ) -> Result<Vec<ForgetRow>, WenlanError> {
        let mut ids = Self::earlier_memory_ids(conn, source_id).await?;
        ids.push(source_id.to_string());
        let mut rows = conn
            .query(
                "SELECT id, COALESCE(version, 1), changelog, supersede_mode, held_reason IS NOT NULL FROM memories \
                 WHERE source = 'memory' AND source_id IN (SELECT value FROM json_each(?1))",
                libsql::params![serde_json::to_string(&ids)?],
            )
            .await
            .map_err(db_err("forget rows"))?;
        let mut out = Vec::new();
        while let Some(row) = rows.next().await.map_err(db_err("forget row"))? {
            let changelog = row
                .get::<Option<String>>(2)
                .ok()
                .flatten()
                .filter(|value| !value.trim().is_empty())
                .and_then(|value| serde_json::from_str(&value).ok())
                .unwrap_or_default();
            out.push(ForgetRow {
                id: row.get::<String>(0).map_err(db_err("forget row id"))?,
                version: row.get::<i64>(1).map_err(db_err("forget row version"))?,
                changelog,
                mode: row.get::<Option<String>>(3).ok().flatten(),
                held: row.get::<i64>(4).map_err(db_err("forget row hold"))? != 0,
            });
        }
        Ok(out)
    }

    async fn finish_removal_transaction<T>(
        conn: &libsql::Connection,
        result: Result<T, WenlanError>,
        context: &str,
    ) -> Result<T, WenlanError> {
        match result {
            Ok(value) => {
                super::commit_or_rollback(conn)
                    .await
                    .map_err(|e| WenlanError::VectorDb(format!("{context} commit: {e}")))?;
                Ok(value)
            }
            Err(error) => {
                let _ = conn.execute("ROLLBACK", ()).await;
                Err(error)
            }
        }
    }
}

#[cfg(test)]
#[path = "removal_tests.rs"]
mod tests;
