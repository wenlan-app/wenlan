// SPDX-License-Identifier: Apache-2.0
//! What the reminder (UX-MEM-8) weighs a search hit by: how close its meaning
//! is to the prompt, and how rare the words they share are in the Space.
//!
//! It runs inside a prompt's time budget, and a local query never yields by
//! itself. So the lock is taken for one query at a time, with a yield before
//! each, which is where the budget can stop it.

use std::collections::HashMap;

use super::{push_read_scope_filter_folded, MemoryDB, WenlanError};
use crate::chat_check::word_forms;
use crate::read_scope::ReadScope;

fn is_chinese(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF)
}

impl MemoryDB {
    /// Cosine closeness of each memory's nearest part to the prompt. `None`
    /// while no search model is loaded.
    pub(crate) async fn fact_closeness(
        &self,
        prompt: &str,
        ids: &[&str],
    ) -> Result<Option<HashMap<String, f64>>, WenlanError> {
        let Some(vector) = self.search_vector_sql(prompt)? else {
            return Ok(None);
        };
        let mut closeness = HashMap::new();
        for id in ids {
            let distance: Option<f64> = self
                .fact_number(
                    "SELECT MIN(vector_distance_cos(embedding, vector32(?1))) FROM memories
                     WHERE source = 'memory' AND source_id = ?2 AND embedding IS NOT NULL",
                    vec![vector.clone().into(), id.to_string().into()],
                )
                .await?;
            if let Some(distance) = distance {
                closeness.insert(id.to_string(), 1.0 - distance);
            }
        }
        Ok(Some(closeness))
    }

    /// How many whole memories the Space holds, or how many of them hold
    /// `stem` (see [`word_forms`]) in the title or the text.
    pub(crate) async fn memories_holding(
        &self,
        scope: &ReadScope,
        stem: Option<&str>,
    ) -> Result<usize, WenlanError> {
        let mut conditions = vec!["m.source = 'memory'".to_string()];
        let mut values = Vec::new();
        push_read_scope_filter_folded(scope, "m.space", &mut conditions, &mut values);
        let mut from = "memories m";
        match stem {
            None => {}
            // The word index keeps a run of Chinese as one word, so a pair of
            // characters is looked up in the text itself.
            Some(stem) if stem.chars().any(is_chinese) => {
                conditions.push("instr(m.title || ' ' || m.content, ?) > 0".to_string());
                values.push(stem.to_string().into());
            }
            Some(stem) => {
                // CROSS JOIN: the word index is read first. Left to choose, the
                // database can go through every memory of a large Space instead,
                // which took 50 times as long (2026-12-26, 2,434 memories).
                from = "memories_fts CROSS JOIN memories m ON m.rowid = memories_fts.rowid";
                conditions.push("memories_fts MATCH ?".to_string());
                let forms: Vec<String> = word_forms(stem)
                    .iter()
                    .map(|form| format!("\"{form}\""))
                    .collect();
                values.push(forms.join(" OR ").into());
            }
        }
        let sql = format!(
            "SELECT CAST(COUNT(DISTINCT m.source_id) AS REAL) FROM {from} WHERE {}",
            conditions.join(" AND ")
        );
        Ok(self.fact_number(&sql, values).await?.unwrap_or(0.0) as usize)
    }

    async fn fact_number(
        &self,
        sql: &str,
        values: Vec<libsql::Value>,
    ) -> Result<Option<f64>, WenlanError> {
        tokio::task::yield_now().await;
        let failed = |e: libsql::Error| WenlanError::VectorDb(format!("fact evidence: {e}"));
        let conn = self.conn.lock().await;
        let mut rows = conn.query(sql, values).await.map_err(failed)?;
        match rows.next().await.map_err(failed)? {
            Some(row) => row.get(0).map_err(failed),
            None => Ok(None),
        }
    }
}
