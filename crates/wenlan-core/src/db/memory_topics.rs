// SPDX-License-Identifier: Apache-2.0
//! Each memory's home topic inside a project (UX-MEM-12). Nothing else reads
//! or writes it: the map's topics are links of their own.

use std::collections::{BTreeMap, HashMap};

use wenlan_types::requests::MemoryProject;

use super::MemoryDB;
use crate::memory_topics::Homes;
use crate::WenlanError;

fn db_err(context: &str) -> impl Fn(libsql::Error) -> WenlanError + '_ {
    move |e| WenlanError::VectorDb(format!("{context}: {e}"))
}

fn key(project: &MemoryProject) -> Result<String, WenlanError> {
    serde_json::to_string(project)
        .map_err(|e| WenlanError::VectorDb(format!("memory topic project: {e}")))
}

impl MemoryDB {
    /// Migration 176: a memory's home topic in one project; an empty topic is
    /// a memory read but not filed.
    pub(super) async fn migrate_176_memory_topic_homes(
        &self,
        prior_version: i64,
    ) -> Result<(), WenlanError> {
        self.backup_before_migration(176, prior_version).await?;
        let conn = self.conn.lock().await;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS memory_topic_homes (
                 project TEXT NOT NULL,
                 source_id TEXT NOT NULL,
                 topic TEXT NOT NULL DEFAULT '',
                 PRIMARY KEY (project, source_id)
             );
             PRAGMA user_version = 176;",
        )
        .await
        .map_err(db_err("m176 memory topic homes"))?;
        Ok(())
    }

    /// The homes in every sorted project. A memory not in its project's list
    /// has not been read for it yet.
    pub async fn memory_topic_homes(&self) -> Result<BTreeMap<MemoryProject, Homes>, WenlanError> {
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT project, source_id, topic FROM memory_topic_homes",
                (),
            )
            .await
            .map_err(db_err("memory topic homes"))?;
        let mut projects: HashMap<String, Homes> = HashMap::new();
        while let Some(row) = rows.next().await.map_err(db_err("memory topic home"))? {
            let get = |i| row.get::<String>(i).map_err(db_err("memory topic home"));
            projects
                .entry(get(0)?)
                .or_default()
                .insert(get(1)?, Some(get(2)?).filter(|topic| !topic.is_empty()));
        }
        Ok(projects
            .into_iter()
            .filter_map(|(project, homes)| Some((serde_json::from_str(&project).ok()?, homes)))
            .collect())
    }

    /// Keep `homes` for `project`, all or none of them. `replace` drops the
    /// project's earlier ones, as sorting it again does; without it a memory
    /// that has a home keeps it, since a sort may have finished meanwhile.
    pub async fn set_memory_topic_homes(
        &self,
        project: &MemoryProject,
        homes: &Homes,
        replace: bool,
    ) -> Result<(), WenlanError> {
        let project = key(project)?;
        let conn = self.conn.lock().await;
        conn.execute("BEGIN IMMEDIATE", ())
            .await
            .map_err(db_err("begin memory topics"))?;
        let written = async {
            if replace {
                conn.execute(
                    "DELETE FROM memory_topic_homes WHERE project = ?1",
                    libsql::params![project.clone()],
                )
                .await?;
            }
            for (id, topic) in homes {
                conn.execute(
                    "INSERT OR IGNORE INTO memory_topic_homes (project, source_id, topic)
                     VALUES (?1, ?2, ?3)",
                    libsql::params![
                        project.clone(),
                        id.clone(),
                        topic.clone().unwrap_or_default()
                    ],
                )
                .await?;
            }
            Ok::<_, libsql::Error>(())
        }
        .await;
        if let Err(error) = written {
            let _ = conn.execute("ROLLBACK", ()).await;
            return Err(db_err("write memory topics")(error));
        }
        super::commit_or_rollback(&conn)
            .await
            .map_err(db_err("commit memory topics"))?;
        Ok(())
    }
}
