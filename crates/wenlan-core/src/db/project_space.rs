// SPDX-License-Identifier: Apache-2.0
//! The Space a repository gets at its first save (UX-CLI-5), and the earlier
//! saves that come along. Whether the repository is the person's is the
//! caller's question: it reads the folder, the daemon does not.

use super::{not_held, not_hidden_by_superseder, not_self_archived, MemoryDB, UNFILED_SPACE_ID};
use crate::export::knowledge::collision_key;
use crate::read_scope::ReadScope;
use crate::WenlanError;
use std::collections::{HashMap, HashSet};
use wenlan_types::folder_space::Project;
use wenlan_types::Space;

/// The Space of a repository, as [`MemoryDB::project_space`] found or made it.
#[derive(Debug)]
pub struct ProjectSpace {
    pub space: Space,
    pub made: bool,
    /// The earlier saves of this repository moved into it.
    pub joined: Vec<String>,
    /// How many of `joined` a reader sees: replaced ones move unmentioned.
    pub joined_visible: usize,
}

/// Remembers the Space made for a repository by id, so a rename keeps it and a
/// removal is not undone by the next save.
fn record_key(root: &str) -> String {
    format!("project_space:{root}")
}

/// The Space a name last belonged to before a rename: a repository of that name
/// whose Space was not made here still finds it.
fn renamed_key(name: &str) -> String {
    format!("space_renamed_from:{name}")
}

/// Called by a rename, in its transaction.
pub(super) async fn remember_rename(
    conn: &libsql::Connection,
    old: &str,
    new: &str,
) -> Result<(), WenlanError> {
    conn.execute(
        "INSERT INTO app_metadata (key, value) SELECT ?1, id FROM spaces WHERE name = ?2
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        libsql::params![renamed_key(old), new],
    )
    .await
    .map_err(failed("rename"))?;
    Ok(())
}

fn failed(what: &'static str) -> impl Fn(libsql::Error) -> WenlanError {
    move |error| WenlanError::VectorDb(format!("project_space {what}: {error}"))
}

impl MemoryDB {
    /// The Space saves from `project` go to, made now when there is none. A
    /// conflict says why none is made: the person set a default Space, removed
    /// the one made before, has a Space whose name differs only in case, or
    /// kept things of a removed Space of this name, which are not this one's.
    pub async fn project_space(&self, project: &Project) -> Result<ProjectSpace, WenlanError> {
        let root = project.root.to_string_lossy().into_owned();
        let recorded = self.get_app_metadata(&record_key(&root)).await?;
        if let Some(id) = &recorded {
            if let Some(space) = self.get_space_by_id(id).await? {
                return Ok(ProjectSpace::found(space));
            }
        }
        if let Some(space) = self.get_space(&project.name).await? {
            return Ok(ProjectSpace::found(space));
        }
        if recorded.is_some() {
            return Err(WenlanError::Conflict(format!(
                "The Space made for {root} was removed, so none is made again."
            )));
        }
        if let Some(id) = self.get_app_metadata(&renamed_key(&project.name)).await? {
            if let Some(space) = self.get_space_by_id(&id).await? {
                // Made for a repository of the same folder name elsewhere: it
                // went on under its new name, and this one gets its own.
                if !self.made_for_a_project(&space.name).await? {
                    return Ok(ProjectSpace::found(space));
                }
            }
        }
        if let Some(default) = self.get_default_space().await? {
            return Err(WenlanError::Conflict(format!(
                "Saves go to '{}', the default Space.",
                default.name
            )));
        }
        match self.make_project_space(project, &root).await {
            // Another tool's first save made it in between.
            Err(WenlanError::Conflict(reason)) => match self.get_space(&project.name).await? {
                Some(space) => Ok(ProjectSpace::found(space)),
                None => Err(WenlanError::Conflict(reason)),
            },
            made => made,
        }
    }

    /// Remove a Space. One made for a repository gives its saves and pages back
    /// to no Space, so a later Space of the same name does not take them; where
    /// that cannot be done, and for any other Space, they keep its name. Says
    /// whether they were given back.
    pub async fn remove_space(&self, name: &str) -> Result<bool, WenlanError> {
        if self.made_for_a_project(name).await? {
            match self.delete_space(name, "unassign").await {
                Err(WenlanError::Conflict(_)) => {}
                done => return done.map(|()| true),
            }
        }
        self.delete_space(name, "keep").await.map(|()| false)
    }

    async fn made_for_a_project(&self, name: &str) -> Result<bool, WenlanError> {
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT 1 FROM spaces s JOIN app_metadata m ON m.value = s.id
                 WHERE s.name = ?1 AND substr(m.key, 1, length(?2)) = ?2",
                libsql::params![name, record_key("")],
            )
            .await
            .map_err(failed("origin"))?;
        Ok(rows.next().await.map_err(failed("origin"))?.is_some())
    }

    /// One transaction: the Space, its record and the earlier saves.
    async fn make_project_space(
        &self,
        project: &Project,
        root: &str,
    ) -> Result<ProjectSpace, WenlanError> {
        let name = project.name.as_str();
        super::reject_reserved_space_name(name)?;
        let _space_write_guard = self.space_write_lock.lock().await;
        let conn = self.conn.lock().await;
        let tx = conn
            .transaction_with_behavior(libsql::TransactionBehavior::Immediate)
            .await
            .map_err(failed("begin"))?;
        let mut order = 0;
        let mut rows = tx
            .query("SELECT name, sort_order FROM spaces", ())
            .await
            .map_err(failed("names"))?;
        while let Some(row) = rows.next().await.map_err(failed("names"))? {
            let existing: String = row.get(0).map_err(failed("names"))?;
            if collision_key(&existing) == collision_key(name) {
                return Err(WenlanError::Conflict(format!(
                    "A Space named \"{existing}\" already exists."
                )));
            }
            order = order.max(row.get::<i64>(1).unwrap_or(-1) + 1);
        }
        drop(rows);
        let mut left = tx
            .query(
                "SELECT 1 FROM memories WHERE space = ?1
                 UNION ALL SELECT 1 FROM pages WHERE space = ?1 OR workspace = ?1 LIMIT 1",
                [name],
            )
            .await
            .map_err(failed("left over"))?;
        if left.next().await.map_err(failed("left over"))?.is_some() {
            return Err(WenlanError::Conflict(format!(
                "A removed Space named \"{name}\" left saves or pages behind."
            )));
        }
        drop(left);

        let id = uuid::Uuid::new_v4().to_string();
        let now = chrono::Utc::now().timestamp();
        tx.execute(
            "INSERT INTO spaces (id, name, suggested, sort_order, created_at, updated_at)
             VALUES (?1, ?2, 0, ?3, ?4, ?4)",
            libsql::params![id.as_str(), name, order, now as f64],
        )
        .await
        .map_err(failed("insert"))?;
        tx.execute(
            "INSERT INTO app_metadata (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            libsql::params![record_key(root), id.as_str()],
        )
        .await
        .map_err(failed("record"))?;

        let earlier = earlier_saves(&tx, root, project.remote.as_deref()).await?;
        for source_id in earlier.keys() {
            // By `source_id`, so the parts kept beside a memory move with it.
            tx.execute(
                "UPDATE memories
                 SET space = ?1, version = version + 1,
                     needs_reembed = needs_reembed OR source = 'memory',
                     last_modified = MAX(last_modified + 1, ?2)
                 WHERE source_id = ?3 AND space = ?4",
                libsql::params![name, now, source_id.as_str(), UNFILED_SPACE_ID],
            )
            .await
            .map_err(failed("move"))?;
        }
        tx.commit().await.map_err(failed("commit"))?;
        drop(conn);
        let space = self
            .get_space_by_id(&id)
            .await?
            .ok_or_else(|| WenlanError::NotFound(format!("space '{name}' not found")))?;
        Ok(ProjectSpace {
            space,
            made: true,
            joined_visible: earlier.values().filter(|visible| **visible).count(),
            joined: earlier.into_keys().collect(),
        })
    }
}

impl ProjectSpace {
    fn found(space: Space) -> Self {
        Self {
            space,
            made: false,
            joined: Vec::new(),
            joined_visible: 0,
        }
    }
}

/// Memories in no Space whose conversation ran in this repository, and whether
/// a reader sees each. A memory and the one that replaced it are only compared
/// within one Space, so a pair moves together or not at all.
async fn earlier_saves(
    conn: &libsql::Connection,
    root: &str,
    remote: Option<&str>,
) -> Result<HashMap<String, bool>, WenlanError> {
    let visible = not_hidden_by_superseder(&ReadScope::Global, "m");
    let mut rows = conn
        .query(
            &format!(
                "SELECT DISTINCT m.source_id, {visible}
                 FROM memories m JOIN agent_sessions s ON s.id = m.session_id
                 WHERE m.source = 'memory' AND m.space = ?1
                   AND (s.repo_root = ?2 OR (?3 IS NOT NULL AND s.repo_remote = ?3))
                   AND COALESCE(m.memory_type, '') NOT IN ('preference', 'identity')
                   AND m.pending_revision = 0 AND {} AND {}
                   AND NOT EXISTS (SELECT 1 FROM edges e
                       WHERE e.edge_type = 'cites' AND e.dst_kind = 'memory'
                         AND e.valid_until IS NULL AND e.dst_id = m.source_id)",
                not_held("m"),
                not_self_archived("m"),
            ),
            libsql::params![UNFILED_SPACE_ID, root, remote],
        )
        .await
        .map_err(failed("earlier saves"))?;
    let mut saves = HashMap::new();
    while let Some(row) = rows.next().await.map_err(failed("earlier saves"))? {
        let id: String = row.get(0).map_err(failed("earlier saves"))?;
        saves.insert(id, row.get::<i64>(1).unwrap_or(1) != 0);
    }
    drop(rows);
    if saves.is_empty() {
        return Ok(saves);
    }

    let mut rows = conn
        .query(
            "SELECT DISTINCT source_id, supersedes FROM memories
             WHERE source = 'memory' AND space = ?1 AND supersedes IS NOT NULL",
            libsql::params![UNFILED_SPACE_ID],
        )
        .await
        .map_err(failed("replaced saves"))?;
    let mut pairs = Vec::new();
    while let Some(row) = rows.next().await.map_err(failed("replaced saves"))? {
        pairs.push((
            row.get::<String>(0).map_err(failed("replaced saves"))?,
            row.get::<String>(1).map_err(failed("replaced saves"))?,
        ));
    }
    drop(rows);
    loop {
        let split: HashSet<String> = pairs
            .iter()
            .filter(|(new, old)| saves.contains_key(new) != saves.contains_key(old))
            .flat_map(|(new, old)| [new.clone(), old.clone()])
            .collect();
        let before = saves.len();
        saves.retain(|id, _| !split.contains(id));
        if saves.len() == before {
            return Ok(saves);
        }
    }
}

#[cfg(test)]
#[path = "project_space_test.rs"]
mod tests;
