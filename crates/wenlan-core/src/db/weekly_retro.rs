// SPDX-License-Identifier: Apache-2.0
//! The rows the weekly pass reads (UX-SKILL-54): kept preferences, tool
//! problems and lessons that happened again in another conversation.

use std::collections::BTreeMap;

use super::{not_hidden_by_superseder, not_self_archived, MemoryDB, UNFILED_SPACE_ID};
use crate::read_scope::ReadScope;
use crate::weekly_retro::{RetroKind, RetroMemory};
use crate::WenlanError;

fn db_err(context: &str) -> impl Fn(libsql::Error) -> WenlanError + '_ {
    move |error| WenlanError::Generic(format!("{context}: {error}"))
}

impl MemoryDB {
    /// Kept items that were seen again in at least one other conversation,
    /// with every conversation they showed in. Items that are forgotten,
    /// replaced, hidden or only proposed are left out, and so is a
    /// preference that lives in a Space (that Space's, not the person's).
    pub async fn weekly_retro_memories(&self) -> Result<Vec<RetroMemory>, WenlanError> {
        let sql = format!(
            "SELECT m.source_id, m.memory_type, m.content, COALESCE(m.confirmed, 0),
                    s.tool, s.external_id
               FROM memories m
               LEFT JOIN agent_sessions s ON s.id = m.session_id
              WHERE m.source = 'memory' AND m.chunk_index = 0
                AND m.memory_type IN ('preference', 'gotcha', 'lesson')
                AND (m.memory_type != 'preference'
                     OR m.space IS NULL OR m.space = '' OR m.space = '{UNFILED_SPACE_ID}')
                AND COALESCE(m.pending_revision, 0) = 0
                AND COALESCE(m.is_recap, 0) = 0
                AND {archived} AND {hidden}
                AND EXISTS (SELECT 1 FROM preference_seen_again a
                             WHERE a.memory_id = m.source_id)
              ORDER BY m.created_at, m.source_id",
            archived = not_self_archived("m"),
            hidden = not_hidden_by_superseder(&ReadScope::Global, "m"),
        );
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(&sql, ())
            .await
            .map_err(db_err("weekly retro memories"))?;
        let mut out: Vec<RetroMemory> = Vec::new();
        while let Some(row) = rows.next().await.map_err(db_err("weekly retro row"))? {
            let kind = match row.get::<String>(1).unwrap_or_default().as_str() {
                "preference" => RetroKind::Preference,
                _ => RetroKind::Lesson,
            };
            let first = match (row.get::<String>(4), row.get::<String>(5)) {
                (Ok(tool), Ok(id)) => Some((tool, id)),
                _ => None,
            };
            out.push(RetroMemory {
                id: row.get(0).unwrap_or_default(),
                kind,
                text: row.get(2).unwrap_or_default(),
                first,
                again: Vec::new(),
                confirmed: row.get::<i64>(3).unwrap_or(0) == 1,
                forgotten: false,
            });
        }
        drop(rows);
        let mut again: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
        let mut rows = conn
            .query(
                "SELECT memory_id, tool, external_id FROM preference_seen_again
                  ORDER BY seen_at, session_id",
                (),
            )
            .await
            .map_err(db_err("weekly retro seen again"))?;
        while let Some(row) = rows
            .next()
            .await
            .map_err(db_err("weekly retro seen again row"))?
        {
            again
                .entry(row.get(0).unwrap_or_default())
                .or_default()
                .push((
                    row.get(1).unwrap_or_default(),
                    row.get(2).unwrap_or_default(),
                ));
        }
        for memory in &mut out {
            memory.again = again.remove(&memory.id).unwrap_or_default();
        }
        Ok(out)
    }
}
