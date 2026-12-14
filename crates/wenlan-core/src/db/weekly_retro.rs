// SPDX-License-Identifier: Apache-2.0
//! The rows the weekly pass reads (UX-SKILL-54): kept preferences, tool
//! problems and lessons that happened again in another conversation.

use std::collections::{BTreeMap, BTreeSet};

use super::night_links::NightChange;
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
    /// replaced, hidden or only proposed are left out, and so are items that
    /// live in a Space (that Space's, not the person's). A preference must be
    /// one a night kept (`source_agent = 'wenlan'`). Only preferences must
    /// match the person's words. An AI may have found a lesson or gotcha.
    /// `undone` holds the `preference:<id>` and `lesson:<id>`
    /// entries the person took back; an item a night tidied out of one of
    /// those into a new memory stays out too.
    pub async fn weekly_retro_memories(
        &self,
        undone: &BTreeSet<String>,
    ) -> Result<Vec<RetroMemory>, WenlanError> {
        let from_undone = self.undone_descendants(undone).await?;
        let sql = format!(
            "SELECT m.source_id, m.memory_type, m.content, COALESCE(m.confirmed, 0),
                    s.tool, s.external_id
               FROM memories m
               LEFT JOIN agent_sessions s ON s.id = m.session_id
              WHERE m.source = 'memory' AND m.chunk_index = 0
                AND m.memory_type IN ('preference', 'gotcha', 'lesson')
                AND (m.memory_type != 'preference' OR m.source_agent = 'wenlan')
                AND (m.space IS NULL OR m.space = '' OR m.space = '{UNFILED_SPACE_ID}')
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
            let id: String = row.get(0).unwrap_or_default();
            if from_undone.contains(&id) {
                continue;
            }
            out.push(RetroMemory {
                id,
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
        drop(rows);
        drop(conn);
        let mut matched = Vec::new();
        for mut memory in out {
            if memory.kind != RetroKind::Preference
                || self.memory_in_own_words(&memory.id, &memory.text).await?
            {
                memory.again = again.remove(&memory.id).unwrap_or_default();
                matched.push(memory);
            }
        }
        Ok(matched)
    }

    /// The memories a night's tidy wrote or kept in place of an item whose
    /// `preference:<id>` or `lesson:<id>` is in `undone`, however many
    /// tidies deep. A night that was taken back is not followed.
    async fn undone_descendants(
        &self,
        undone: &BTreeSet<String>,
    ) -> Result<BTreeSet<String>, WenlanError> {
        let roots: BTreeSet<String> = undone
            .iter()
            .filter_map(|entry| {
                entry
                    .strip_prefix("preference:")
                    .or_else(|| entry.strip_prefix("lesson:"))
            })
            .map(str::to_owned)
            .collect();
        if roots.is_empty() {
            return Ok(BTreeSet::new());
        }
        let data: Vec<String> = {
            let conn = self.conn.lock().await;
            let mut rows = conn
                .query(
                    "SELECT h.data FROM thing_history h
                      WHERE h.op = 'thing.dream'
                        AND NOT EXISTS (SELECT 1 FROM thing_history u
                                         WHERE u.thing_id = h.thing_id
                                           AND u.op = 'thing.dream_undo'
                                           AND json_extract(u.data, '$.seq') = h.seq)
                      ORDER BY h.seq",
                    (),
                )
                .await
                .map_err(db_err("weekly retro tidies"))?;
            let mut out = Vec::new();
            while let Some(row) = rows.next().await.map_err(db_err("weekly retro tidy"))? {
                out.push(row.get::<String>(0).unwrap_or_default());
            }
            out
        };
        // old -> new, from every tidy a night recorded.
        let mut next: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for data in data {
            let changes = serde_json::from_str::<serde_json::Value>(&data)
                .ok()
                .and_then(|entry| entry.get("changes").cloned())
                .and_then(|changes| serde_json::from_value::<Vec<NightChange>>(changes).ok())
                .unwrap_or_default();
            for change in changes {
                if let NightChange::Tidy { old, new, .. } = change {
                    for id in old {
                        next.entry(id).or_default().push(new.clone());
                    }
                }
            }
        }
        let mut found = BTreeSet::new();
        let mut queue: Vec<String> = roots.into_iter().collect();
        while let Some(id) = queue.pop() {
            for new in next.get(&id).into_iter().flatten() {
                if found.insert(new.clone()) {
                    queue.push(new.clone());
                }
            }
        }
        Ok(found)
    }
}
