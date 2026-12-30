// SPDX-License-Identifier: Apache-2.0
//! What Wenlan keeps while it follows AI tools' memory
//! (`crate::ai_memory_import`): whether the person turned following on, and
//! a ledger of every tool memory already decided, with the point it became.
//! Also the lookup of which Space a Claude Code project's memory belongs in.
//!
//! The ledger lives in `source_sync_state` under its own source id, one row
//! per memory (keyed by [`crate::ai_memory_import::memory_key`]); the row's
//! `content_hash` column holds the [`Decided`] outcome as JSON.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use super::MemoryDB;
use crate::ai_memory_import::{ImportCounts, MemoryTool};
use crate::WenlanError;

/// Where following is recorded: the [`AiMemoryImport`] record while it is
/// on, a [`TurnedOff`] note once the person turned it off. Unset, nobody has
/// decided yet (see [`Following`]).
const FOLLOW_KEY: &str = "ai_memory_import_v1";
/// Set once the person was told that following brought something in.
const TOLD_KEY: &str = "ai_memory_told_v1";
/// The rule holds are judged by. Raised whenever holds made or kept by an
/// earlier build have to be judged once more: 2 after passes whose model
/// calls all failed, 3 after holds came back for notes that were set aside
/// as not knowledge, 4 once a conflict had to quote both sentences.
pub const HOLD_RULE: u32 = 4;

/// The ledger's source id in `source_sync_state`.
pub(crate) const LEDGER: &str = "ai-memory";

fn db_err(context: &str) -> impl Fn(libsql::Error) -> WenlanError + '_ {
    move |e| WenlanError::VectorDb(format!("{context}: {e}"))
}

/// Following, while it is on.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AiMemoryImport {
    /// When the person turned it on.
    pub at: i64,
    #[serde(default)]
    pub version: u32,
    /// When the tools' memory was last read, and what that pass did.
    #[serde(default)]
    pub last_at: i64,
    pub counts: ImportCounts,
    /// How many memories each tool keeps, as in `agent_sessions.tool`.
    #[serde(default)]
    pub by_tool: Vec<(String, usize)>,
    /// What the last pass left waiting for a model, by tool: those memories
    /// are not read yet. A tool with none is left out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waiting_by_tool: Vec<(String, usize)>,
    /// Tools the person stopped following, by name: their memories are not
    /// read until the person follows that tool again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stopped: Vec<String>,
}

/// What [`FOLLOW_KEY`] holds once the person turned following off.
#[derive(serde::Serialize)]
struct TurnedOff {
    /// When the person turned it off.
    off_at: i64,
}

/// Whether what AI tools remember is followed, and who decided.
#[derive(Debug, Clone, PartialEq)]
pub enum Following {
    /// Nobody decided: it starts by itself once background AI is ready and
    /// a tool keeps memories here (UX-MEM-9).
    Undecided,
    On(AiMemoryImport),
    /// The person turned it off: it never restarts by itself.
    Off,
}

/// What became of one tool memory.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "o", rename_all = "snake_case")]
pub enum Decided {
    /// Written as this point, with the fingerprint of the words written
    /// ([`crate::ai_memory_import::text_hash`]): a point whose words no
    /// longer match was edited after, and is not Wenlan's to change.
    Point {
        id: String,
        hash: String,
    },
    Sensitive,
    NotKnowledge,
    /// Wenlan already held it.
    Already,
    Same {
        id: String,
    },
    Echo {
        id: String,
    },
    /// Disagreed with what Wenlan holds, or could not be told apart.
    Conflict {
        #[serde(default)]
        held: Option<String>,
        #[serde(default)]
        rule: u32,
    },
    /// Kept, but Wenlan's own checks refused to store it (too short to be
    /// a memory, for one).
    Refused,
}

/// One ledger row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerRow {
    pub key: String,
    /// The memory file it was read from, to tell an edit from a new memory.
    pub file: String,
    pub decided: Decided,
    /// The tool's copy no longer has it. Wenlan's point stays (Wenlan's
    /// memory is the record); the row is kept so Undo still finds the point
    /// and the memory coming back is known, not new.
    pub gone: bool,
    /// The project its folder was last seen to belong to (UX-MEM-11), for
    /// when the folder is gone.
    pub project: Option<String>,
}

/// Tool sources for each memory, including notes that have since gone away.
pub fn ai_memory_sources(rows: &[LedgerRow]) -> BTreeMap<String, BTreeSet<String>> {
    let mut sources = BTreeMap::<String, BTreeSet<String>>::new();
    for row in rows {
        let id = match &row.decided {
            Decided::Point { id, .. } | Decided::Same { id } => id,
            _ => continue,
        };
        if let Some(tool) = crate::ai_memory_import::key_tool(&row.key) {
            sources
                .entry(id.clone())
                .or_default()
                .insert(tool.as_str().into());
        }
    }
    sources
}

pub fn ai_memory_left_out(
    rows: &[LedgerRow],
) -> Vec<wenlan_types::ai_memory_import::AiMemoryLeftOut> {
    let mut counts = BTreeMap::<&str, usize>::new();
    for row in rows.iter().filter(|row| !row.gone) {
        let reason = match row.decided {
            Decided::NotKnowledge => Some("not_knowledge"),
            Decided::Sensitive => Some("sensitive"),
            Decided::Already => Some("already"),
            Decided::Echo { .. } => Some("echo"),
            Decided::Refused => Some("refused"),
            _ => None,
        };
        if let Some(reason) = reason {
            *counts.entry(reason).or_default() += 1;
        }
    }
    counts
        .into_iter()
        .map(
            |(reason, notes)| wenlan_types::ai_memory_import::AiMemoryLeftOut {
                reason: reason.into(),
                notes,
            },
        )
        .collect()
}

#[cfg(test)]
mod sources_tests {
    use super::*;
    #[test]
    fn ai_memory_sources_and_left_out_include_gone_sources_only() {
        let row = |tool: &str, decided, gone| LedgerRow {
            key: format!("{tool}\tkey"),
            file: "file".into(),
            decided,
            gone,
            project: None,
        };
        let rows = vec![
            row(
                "codex",
                Decided::Point {
                    id: "one".into(),
                    hash: "h".into(),
                },
                false,
            ),
            row("claude-code", Decided::Same { id: "one".into() }, true),
            row("codex", Decided::Echo { id: "one".into() }, false),
            row("codex", Decided::NotKnowledge, false),
            row("codex", Decided::Sensitive, false),
            row("codex", Decided::Sensitive, true),
        ];
        let sources = ai_memory_sources(&rows);
        assert_eq!(
            sources["one"],
            ["claude-code".to_string(), "codex".to_string()]
                .into_iter()
                .collect()
        );
        let counts = ai_memory_left_out(&rows);
        assert_eq!(
            counts
                .into_iter()
                .map(|v| (v.reason, v.notes))
                .collect::<BTreeMap<_, _>>(),
            [
                ("echo".into(), 1),
                ("not_knowledge".into(), 1),
                ("sensitive".into(), 1)
            ]
            .into_iter()
            .collect()
        );
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Stored {
    f: String,
    #[serde(flatten)]
    d: Decided,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    g: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    p: Option<String>,
}

pub(super) fn conflict_ledger_value(file: &str, source_id: &str) -> Result<String, WenlanError> {
    serde_json::to_string(&Stored {
        f: file.to_string(),
        d: Decided::Conflict {
            held: Some(source_id.to_string()),
            rule: HOLD_RULE,
        },
        g: false,
        p: None,
    })
    .map_err(|e| WenlanError::Generic(format!("ai memory ledger: {e}")))
}

impl MemoryDB {
    pub async fn record_served(
        &self,
        ids: &[String],
        tool: &str,
        session: Option<&str>,
        at: i64,
    ) -> Result<(), WenlanError> {
        if ids.is_empty() || tool == "unknown" {
            return Ok(());
        }
        let conn = self.conn.lock().await;
        let tx = conn.transaction().await.map_err(db_err("served begin"))?;
        tx.execute(
            "DELETE FROM served_points WHERE at < ?1",
            libsql::params![at - 90 * 86400 * 1000],
        )
        .await
        .map_err(db_err("served prune"))?;
        for id in ids {
            tx.execute(
                "INSERT INTO served_points (source_id, tool, session, at) VALUES (?1, ?2, ?3, ?4)",
                libsql::params![id.as_str(), tool, session, at],
            )
            .await
            .map_err(db_err("served insert"))?;
        }
        tx.commit().await.map_err(db_err("served commit"))?;
        Ok(())
    }

    pub async fn served_before(
        &self,
        id: &str,
        tool: &str,
        before: i64,
    ) -> Result<bool, WenlanError> {
        let conn = self.conn.lock().await;
        let mut rows = conn.query("SELECT 1 FROM served_points WHERE source_id = ?1 AND tool = ?2 AND at < ?3 LIMIT 1", libsql::params![id, tool, before]).await.map_err(db_err("served lookup"))?;
        Ok(rows
            .next()
            .await
            .map_err(db_err("served lookup row"))?
            .is_some())
    }

    /// Following, while it is on.
    pub async fn ai_memory_import(&self) -> Result<Option<AiMemoryImport>, WenlanError> {
        Ok(match self.ai_memory_following().await? {
            Following::On(record) => Some(record),
            Following::Undecided | Following::Off => None,
        })
    }

    /// Whether following is on, the person turned it off, or nobody decided.
    /// A record this version cannot read counts as off: nothing starts by
    /// itself over it.
    pub async fn ai_memory_following(&self) -> Result<Following, WenlanError> {
        Ok(match self.get_app_metadata(FOLLOW_KEY).await? {
            None => Following::Undecided,
            Some(value) => {
                serde_json::from_str::<AiMemoryImport>(&value).map_or(Following::Off, Following::On)
            }
        })
    }

    /// Start following by itself (UX-MEM-9): records `record` only while
    /// nobody has decided, in one step, so a person turning it off at the
    /// same moment is never overruled. Returns whether it started.
    pub async fn start_ai_memory_import_if_undecided(
        &self,
        record: &AiMemoryImport,
    ) -> Result<bool, WenlanError> {
        let value = serde_json::to_string(record)
            .map_err(|e| WenlanError::Generic(format!("ai memory import record: {e}")))?;
        self.insert_app_metadata_if_absent(FOLLOW_KEY, &value).await
    }

    /// Whether the person was told that following brought something in.
    pub async fn ai_memory_told(&self) -> Result<bool, WenlanError> {
        Ok(self.get_app_metadata(TOLD_KEY).await?.is_some())
    }

    /// Mark the person as told, at `at`. Returns whether this call is the
    /// one that marked it: only that surface tells them, the others stay
    /// quiet.
    pub async fn claim_ai_memory_told(&self, at: i64) -> Result<bool, WenlanError> {
        self.insert_app_metadata_if_absent(TOLD_KEY, &at.to_string())
            .await
    }

    async fn insert_app_metadata_if_absent(
        &self,
        key: &str,
        value: &str,
    ) -> Result<bool, WenlanError> {
        let conn = self.conn.lock().await;
        let changed = conn
            .execute(
                "INSERT INTO app_metadata (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO NOTHING",
                libsql::params![key, value],
            )
            .await
            .map_err(db_err("ai memory metadata insert"))?;
        Ok(changed > 0)
    }

    /// Record following and what its latest pass did.
    pub async fn record_ai_memory_import(&self, pass: &AiMemoryImport) -> Result<(), WenlanError> {
        let value = serde_json::to_string(pass)
            .map_err(|e| WenlanError::Generic(format!("ai memory import record: {e}")))?;
        self.set_app_metadata(FOLLOW_KEY, &value).await
    }

    /// Save what a running pass did, only while following is still on: one
    /// step, so the person turning it off at the same moment is never
    /// overruled by the pass's own write. Which tools the person stopped
    /// following is theirs alone, so the stored list is kept and the pass's
    /// copy of it is never written. Returns whether it was saved.
    pub async fn save_ai_memory_progress(
        &self,
        pass: &AiMemoryImport,
    ) -> Result<bool, WenlanError> {
        let value = serde_json::to_string(pass)
            .map_err(|e| WenlanError::Generic(format!("ai memory import record: {e}")))?;
        let conn = self.conn.lock().await;
        let changed = conn
            .execute(
                "UPDATE app_metadata
                    SET value = json_set(?2, '$.stopped',
                        json(COALESCE(json_extract(value, '$.stopped'), '[]')))
                  WHERE key = ?1 AND json_extract(value, '$.off_at') IS NULL",
                libsql::params![FOLLOW_KEY, value],
            )
            .await
            .map_err(db_err("ai memory progress"))?;
        Ok(changed > 0)
    }

    /// Whether the ledger contains any row, including rows this version cannot parse.
    pub async fn ai_memory_ledger_nonempty(&self) -> Result<bool, WenlanError> {
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT 1 FROM source_sync_state WHERE source_id = ?1 LIMIT 1",
                libsql::params![LEDGER],
            )
            .await
            .map_err(db_err("ai memory ledger presence"))?;
        Ok(rows
            .next()
            .await
            .map_err(db_err("ai memory ledger presence row"))?
            .is_some())
    }

    /// Every memory decided so far.
    pub async fn ai_memory_ledger(&self) -> Result<Vec<LedgerRow>, WenlanError> {
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT file_path, content_hash FROM source_sync_state WHERE source_id = ?1",
                libsql::params![LEDGER],
            )
            .await
            .map_err(db_err("ai memory ledger"))?;
        let mut out = Vec::new();
        while let Some(row) = rows.next().await.map_err(db_err("ai memory ledger row"))? {
            let key: String = row.get(0).map_err(db_err("ai memory ledger key"))?;
            let raw: String = row.get(1).map_err(db_err("ai memory ledger value"))?;
            // A row this version cannot read is left alone, never acted on.
            if let Ok(stored) = serde_json::from_str::<Stored>(&raw) {
                out.push(LedgerRow {
                    key,
                    file: stored.f,
                    decided: stored.d,
                    gone: stored.g,
                    project: stored.p,
                });
            }
        }
        Ok(out)
    }

    /// Every tool that reported this point, in name order: its first author and
    /// each tool whose own note matched it. Empty when no other tool matched it,
    /// so a point only ever written once shows no source list.
    pub async fn ai_memory_also_from(&self, id: &str) -> Result<Vec<String>, WenlanError> {
        let matched: Vec<String> = self
            .ai_memory_ledger()
            .await?
            .into_iter()
            .filter(|row| matches!(&row.decided, Decided::Same { id: same } if same == id))
            .filter_map(|row| crate::ai_memory_import::key_tool(&row.key))
            .map(|tool| tool.as_str().to_string())
            .collect();
        if matched.is_empty() {
            return Ok(Vec::new());
        }
        let mut tools = matched;
        let mut author = None;
        let conn = self.conn.lock().await;
        let mut rows = conn.query("SELECT source_agent FROM memories WHERE source = 'memory' AND source_id = ?1 AND chunk_index = 0", libsql::params![id]).await.map_err(db_err("ai memory origin"))?;
        if let Some(row) = rows.next().await.map_err(db_err("ai memory origin row"))? {
            if let Ok(Some(agent)) = row.get::<Option<String>>(0) {
                // A point this pass wrote names its tool as `<tool>-memory`.
                let agent = agent.strip_suffix("-memory").unwrap_or(&agent).to_string();
                if !agent.is_empty() {
                    author = Some(agent.clone());
                    tools.push(agent);
                }
            }
        }
        tools.sort();
        tools.dedup();
        // The author's own note matching its own point is not a second
        // source.
        if tools.len() < 2 && author.is_some() {
            return Ok(Vec::new());
        }
        Ok(tools)
    }

    /// Note what became of one memory.
    pub async fn set_ai_memory_decided(
        &self,
        key: &str,
        file: &str,
        decided: &Decided,
    ) -> Result<(), WenlanError> {
        self.set_ai_memory_row(key, file, decided, false, None)
            .await
    }

    /// Note whether the tool's copy still has one memory, keeping what was
    /// decided about it.
    pub async fn set_ai_memory_gone(&self, row: &LedgerRow, gone: bool) -> Result<(), WenlanError> {
        self.set_ai_memory_row(&row.key, &row.file, &row.decided, gone, row.project.clone())
            .await
    }

    /// Note the project of each row in `projects`, by key. Only that is
    /// written, so a decision made meanwhile stays.
    pub async fn set_ai_memory_projects(
        &self,
        projects: &[(String, String)],
    ) -> Result<(), WenlanError> {
        let conn = self.conn.lock().await;
        for (key, project) in projects {
            conn.execute(
                "UPDATE source_sync_state SET content_hash = json_set(content_hash, '$.p', ?3)
                 WHERE source_id = ?1 AND file_path = ?2",
                libsql::params![LEDGER, key.as_str(), project.as_str()],
            )
            .await
            .map_err(db_err("ai memory project"))?;
        }
        Ok(())
    }

    async fn set_ai_memory_row(
        &self,
        key: &str,
        file: &str,
        decided: &Decided,
        gone: bool,
        project: Option<String>,
    ) -> Result<(), WenlanError> {
        let value = serde_json::to_string(&Stored {
            f: file.to_string(),
            d: decided.clone(),
            g: gone,
            p: project,
        })
        .map_err(|e| WenlanError::Generic(format!("ai memory ledger: {e}")))?;
        self.upsert_sync_state(LEDGER, key, 0, &value).await
    }

    /// The memory left its tool: forget the ledger row.
    pub async fn drop_ai_memory_decided(&self, key: &str) -> Result<(), WenlanError> {
        self.delete_sync_state(LEDGER, key).await
    }

    /// Turn following off: every point it wrote is forgotten, except one
    /// the person has edited since (theirs now), and the ledger is cleared,
    /// so turning it on again starts over. Only the rows of points the
    /// person edited, forgot or removed stay, so turning it on again neither
    /// writes those memories again nor lets the tool's old note hold the
    /// person's own edit. That the person turned it off is remembered, also
    /// when it had not started yet: it never starts by itself after
    /// (UX-MEM-9). Releases every tool disagreement hold. Returns the
    /// record, or `None` when following was not on.
    pub async fn undo_ai_memory_import(&self) -> Result<Option<AiMemoryImport>, WenlanError> {
        let was = self.ai_memory_following().await?;
        if let Following::On(_) = &was {
            let ledger = self.ai_memory_ledger().await?;
            self.take_back_and_clear(&ledger).await?;
        }
        let held = {
            let conn = self.conn.lock().await;
            let mut rows = conn
                .query(
                    "SELECT DISTINCT source_id FROM memories
                     WHERE source = 'memory' AND held_reason LIKE '% remembers it differently%'",
                    (),
                )
                .await
                .map_err(db_err("ai memory holds"))?;
            let mut ids = Vec::new();
            while let Some(row) = rows.next().await.map_err(db_err("ai memory holds"))? {
                ids.push(row.get::<String>(0).map_err(db_err("ai memory holds"))?);
            }
            ids
        };
        for id in held {
            self.release_hold(&id).await?;
        }
        if was != Following::Off {
            let off = serde_json::to_string(&TurnedOff {
                off_at: chrono::Utc::now().timestamp(),
            })
            .map_err(|e| WenlanError::Generic(format!("ai memory import off: {e}")))?;
            self.set_app_metadata(FOLLOW_KEY, &off).await?;
        }
        Ok(match was {
            Following::On(pass) => Some(pass),
            Following::Undecided | Following::Off => None,
        })
    }

    /// While following is off, take back whatever a pass still running
    /// noted after it was turned off, so turning it off leaves nothing
    /// behind. Does nothing while following is on.
    pub async fn clear_ai_memory_leftovers(&self) -> Result<usize, WenlanError> {
        if self.ai_memory_import().await?.is_some() {
            return Ok(0);
        }
        let ledger = self.ai_memory_ledger().await?;
        if ledger.is_empty() {
            return Ok(0);
        }
        self.take_back_and_clear(&ledger).await
    }

    /// Take back every row of `ledger` and clear the ledger, keeping only
    /// the rows of points the person changed (see
    /// [`Self::rows_the_person_changed`]). Returns how many points were
    /// forgotten.
    async fn take_back_and_clear(&self, ledger: &[LedgerRow]) -> Result<usize, WenlanError> {
        let changed = self.rows_the_person_changed(ledger).await?;
        let taken = self.take_back_ai_memory_rows(ledger, &[]).await?;
        self.delete_all_sync_state(LEDGER).await?;
        for row in changed {
            self.set_ai_memory_gone(&row, row.gone).await?;
        }
        Ok(taken.len())
    }

    /// The rows of `rows` whose point is no longer as following wrote it:
    /// the person edited it (theirs now), forgot it or removed it. Undo and
    /// stopping keep these rows, so following the tool again knows these
    /// memories: a forgotten one is not written again, and an edited one is
    /// not read as new, where the tool's old note could hold the person's
    /// own edit. Read before anything is taken back, which would make every
    /// taken-back point look removed.
    async fn rows_the_person_changed(
        &self,
        rows: &[LedgerRow],
    ) -> Result<Vec<LedgerRow>, WenlanError> {
        let mut changed = Vec::new();
        for row in rows {
            if let Decided::Point { id, hash } = &row.decided {
                if self.ai_memory_point(id, hash).await? != PointState::Untouched {
                    changed.push(row.clone());
                }
            }
        }
        Ok(changed)
    }

    /// Undo for one tool: every point following brought in from `tool` is
    /// forgotten, except one the person edited since (theirs) or already
    /// forgot (they can still restore it); a point it put on hold is
    /// released unless another tool's note holds it too (the hold then
    /// names that tool). Holds missing from the ledger are released too.
    /// That tool is no longer followed, while the others still are.
    /// Its ledger rows are cleared, so following it again
    /// starts over for it, except the rows of points the person edited,
    /// forgot or removed (see [`Self::rows_the_person_changed`]). Returns
    /// how many points were taken back, or `None` when following is off.
    pub async fn undo_ai_memory_tool(
        &self,
        tool: MemoryTool,
    ) -> Result<Option<usize>, WenlanError> {
        let Some(mut record) = self.ai_memory_import().await? else {
            return Ok(None);
        };
        // Stop it first, so a pass running now leaves the tool alone from
        // its next batch on.
        let name = tool.as_str().to_string();
        if !record.stopped.contains(&name) {
            record.stopped.push(name);
            record.stopped.sort();
            self.record_ai_memory_import(&record).await?;
        }
        let (mine, others): (Vec<LedgerRow>, Vec<LedgerRow>) = self
            .ai_memory_ledger()
            .await?
            .into_iter()
            .partition(|row| crate::ai_memory_import::key_tool(&row.key) == Some(tool));
        let still_held: Vec<String> = others
            .iter()
            .filter_map(|row| match &row.decided {
                Decided::Conflict { held: Some(id), .. } => Some(id.clone()),
                _ => None,
            })
            .collect();
        let changed: HashSet<String> = self
            .rows_the_person_changed(&mine)
            .await?
            .into_iter()
            .map(|row| row.key)
            .collect();
        let taken = self.take_back_ai_memory_rows(&mine, &still_held).await?;
        for row in mine.iter().filter(|row| !changed.contains(&row.key)) {
            self.drop_ai_memory_decided(&row.key).await?;
        }
        // A point another tool's note agreed or disagreed with is now gone,
        // so that note is read again on the next pass, not trusted as known.
        for row in others.iter().filter(|row| {
            matches!(&row.decided,
                Decided::Same { id } | Decided::Conflict { held: Some(id), .. }
                    if taken.contains(id))
        }) {
            self.drop_ai_memory_decided(&row.key).await?;
        }
        // A hold this tool's note made and another tool's note keeps: its
        // reason may still name this tool, so it names the one left.
        for row in &mine {
            let Decided::Conflict { held: Some(id), .. } = &row.decided else {
                continue;
            };
            let Some(other) = others.iter().find_map(|o| match &o.decided {
                Decided::Conflict {
                    held: Some(held), ..
                } if held == id => crate::ai_memory_import::key_tool(&o.key),
                _ => None,
            }) else {
                continue;
            };
            self.rename_hold_reason(id, tool, other).await?;
        }
        let held = {
            let reason = tool.conflict_reason(None);
            let conn = self.conn.lock().await;
            let mut rows = conn
                .query(
                    "SELECT DISTINCT source_id FROM memories WHERE source = 'memory'
                     AND substr(held_reason, 1, length(?1)) = ?1",
                    libsql::params![reason.trim_end_matches('.')],
                )
                .await
                .map_err(db_err("ai memory tool holds"))?;
            let mut ids = Vec::new();
            while let Some(row) = rows.next().await.map_err(db_err("ai memory tool holds"))? {
                ids.push(
                    row.get::<String>(0)
                        .map_err(db_err("ai memory tool holds"))?,
                );
            }
            ids
        };
        for id in held {
            self.release_hold(&id).await?;
        }
        Ok(Some(taken.len()))
    }

    /// Follow a tool the person stopped following again. Returns following
    /// as it stands, or `None` when following is off.
    pub async fn follow_ai_memory_tool_again(
        &self,
        tool: MemoryTool,
    ) -> Result<Option<AiMemoryImport>, WenlanError> {
        let Some(mut record) = self.ai_memory_import().await? else {
            return Ok(None);
        };
        let before = record.stopped.len();
        record.stopped.retain(|t| t != tool.as_str());
        if record.stopped.len() != before {
            self.record_ai_memory_import(&record).await?;
        }
        Ok(Some(record))
    }

    /// Release the holds `rows` put on points (except those in `keep_held`)
    /// and forget the points they wrote that are still as written. Returns
    /// how many points were forgotten.
    async fn take_back_ai_memory_rows(
        &self,
        rows: &[LedgerRow],
        keep_held: &[String],
    ) -> Result<Vec<String>, WenlanError> {
        for row in rows {
            if let Decided::Conflict { held: Some(id), .. } = &row.decided {
                if !keep_held.contains(id) {
                    self.release_hold(id).await?;
                }
            }
        }
        let points: Vec<(String, String)> = rows
            .iter()
            .filter_map(|row| match &row.decided {
                Decided::Point { id, hash } => Some((id.clone(), hash.clone())),
                _ => None,
            })
            .collect();
        self.forget_ai_memory_rows(&points).await
    }

    /// For each tool, how many points following brought in from it are
    /// still in Wenlan as written (not edited or forgotten by the person
    /// since): what Undo for that tool would take back. Tools with none are
    /// left out; the order is the tools' names.
    pub async fn ai_memory_brought_in(&self) -> Result<Vec<(String, usize)>, WenlanError> {
        let ledger = self.ai_memory_ledger().await?;
        let mut written: Vec<(&'static str, &str, &str)> = Vec::new();
        for row in &ledger {
            if let (Decided::Point { id, hash }, Some(tool)) =
                (&row.decided, crate::ai_memory_import::key_tool(&row.key))
            {
                written.push((tool.as_str(), id.as_str(), hash.as_str()));
            }
        }
        if written.is_empty() {
            return Ok(Vec::new());
        }
        let mut now: std::collections::HashMap<String, String> = std::collections::HashMap::new();
        {
            let conn = self.conn.lock().await;
            let mut rows = conn
                .query(
                    "SELECT source_id, COALESCE(authored_content, content) FROM memories
                      WHERE source = 'memory' AND chunk_index = 0
                        AND COALESCE(supersede_mode, '') <> 'evicted'
                        AND source_agent LIKE '%-memory'",
                    (),
                )
                .await
                .map_err(db_err("ai memory brought in"))?;
            while let Some(row) = rows
                .next()
                .await
                .map_err(db_err("ai memory brought in row"))?
            {
                let id: String = row.get(0).map_err(db_err("ai memory brought in id"))?;
                let text = row.get::<String>(1).unwrap_or_default();
                now.insert(id, crate::ai_memory_import::text_hash(&text));
            }
        }
        let mut counts: std::collections::BTreeMap<&str, usize> = Default::default();
        for (tool, id, hash) in written {
            if now.get(id).is_some_and(|h| h == hash) {
                *counts.entry(tool).or_default() += 1;
            }
        }
        Ok(counts
            .into_iter()
            .map(|(tool, n)| (tool.to_string(), n))
            .collect())
    }

    /// Forget points the import wrote, by id and the fingerprint of the
    /// words written, leaving any edited since.
    pub async fn forget_ai_memory_rows(
        &self,
        points: &[(String, String)],
    ) -> Result<Vec<String>, WenlanError> {
        let mut forgotten = Vec::new();
        for (id, hash) in points {
            if self.ai_memory_point(id, hash).await? != PointState::Untouched {
                continue;
            }
            self.delete_by_source_id("memory", id).await?;
            forgotten.push(id.clone());
        }
        Ok(forgotten)
    }

    /// The fingerprint of a point as it is stored now, read back right after
    /// it is written: what [`Self::ai_memory_point`] later compares with. A
    /// long point is stored in parts, so this is not the memory's own text.
    pub async fn ai_memory_point_fingerprint(
        &self,
        id: &str,
    ) -> Result<Option<String>, WenlanError> {
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT COALESCE(authored_content, content) FROM memories
                  WHERE source = 'memory' AND source_id = ?1 AND chunk_index = 0",
                libsql::params![id],
            )
            .await
            .map_err(db_err("ai memory fingerprint"))?;
        Ok(rows
            .next()
            .await
            .map_err(db_err("ai memory fingerprint row"))?
            .map(|row| {
                crate::ai_memory_import::text_hash(&row.get::<String>(0).unwrap_or_default())
            }))
    }

    /// Whether a point the import wrote is still there, and still as written
    /// (its stored words match the fingerprint taken when it was written).
    pub async fn ai_memory_point(&self, id: &str, hash: &str) -> Result<PointState, WenlanError> {
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT COALESCE(authored_content, content) FROM memories
                  WHERE source = 'memory' AND source_id = ?1 AND chunk_index = 0
                    AND COALESCE(supersede_mode, '') <> 'evicted'",
                libsql::params![id],
            )
            .await
            .map_err(db_err("ai memory point"))?;
        Ok(
            match rows.next().await.map_err(db_err("ai memory point row"))? {
                Some(row) => {
                    let text = row.get::<String>(0).unwrap_or_default();
                    if crate::ai_memory_import::text_hash(&text) == hash {
                        PointState::Untouched
                    } else {
                        PointState::PersonEdited
                    }
                }
                None => PointState::Gone,
            },
        )
    }

    /// The Space a written point is in now (`None`: unsorted), so an edit
    /// of its memory stays where the person may have moved it.
    pub async fn ai_memory_point_space(&self, id: &str) -> Result<Option<String>, WenlanError> {
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT space FROM memories
                  WHERE source = 'memory' AND source_id = ?1 AND chunk_index = 0",
                libsql::params![id],
            )
            .await
            .map_err(db_err("ai memory point space"))?;
        Ok(
            match rows
                .next()
                .await
                .map_err(db_err("ai memory point space row"))?
            {
                Some(row) => row
                    .get::<Option<String>>(0)
                    .unwrap_or(None)
                    .filter(|s| !s.is_empty() && s != super::UNFILED_SPACE_ID),
                None => None,
            },
        )
    }

    /// The registered Space most of a Claude Code project's conversations
    /// went to: the project's memory belongs there too. Conversations are
    /// found by their transcript, which lives in the project's folder. `None`
    /// when none went to a registered Space.
    pub async fn space_for_transcript_folder(
        &self,
        folder: &str,
    ) -> Result<Option<String>, WenlanError> {
        let folder = folder.trim_end_matches('/');
        if folder.is_empty() {
            return Ok(None);
        }
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT a.space FROM agent_sessions a
                   JOIN spaces sp ON sp.name = a.space
                  WHERE sp.id <> ?3
                    AND (substr(a.transcript_path, 1, length(?1) + 1) = ?1 || '/'
                         OR substr(a.transcript_path, 1, length(?2) + 1) = ?2 || '\\')
                  GROUP BY a.space
                  ORDER BY COUNT(*) DESC, MAX(a.last_write_at) DESC
                  LIMIT 1",
                libsql::params![folder, folder, super::UNFILED_SPACE_ID],
            )
            .await
            .map_err(db_err("ai memory import space"))?;
        Ok(
            match rows
                .next()
                .await
                .map_err(db_err("ai memory import space row"))?
            {
                Some(row) => row.get::<Option<String>>(0).unwrap_or(None),
                None => None,
            },
        )
    }
}

/// A written point, as it stands now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointState {
    /// As the import wrote it: it follows its memory.
    Untouched,
    /// Edited since it was written (by the person, or at their word): theirs,
    /// never changed or removed by following.
    PersonEdited,
    /// The person removed or forgot it: it does not come back, and a
    /// forgotten one is left for the person to restore.
    Gone,
}
