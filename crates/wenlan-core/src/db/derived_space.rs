// SPDX-License-Identifier: Apache-2.0
//! Which Space something Wenlan writes by itself goes to (docs/ux/spec.md,
//! UX-CHAT-5). Five paths write memories nobody asked for: a night's points,
//! its preferences, tool problems and lessons, a tidy that merges or updates,
//! the old-memory pass, and the filing of old points. They all decide here.
//!
//! The rules:
//! - A rewrite keeps exactly the Space of what it takes the place of
//!   ([`rewrite_space`]); never "whatever the default is".
//! - A new write from a conversation goes to the Space the conversation's
//!   label named, else the one its repository's conversation is recorded
//!   under, else its folder's, else the thing's other conversations',
//!   else the default Space. But a Space shared with other people (a team's,
//!   or one shared by folder) is written only when a fact the person set up
//!   backs that Space for the conversation ([`SpaceFacts::backs`]); a label
//!   alone is a model's guess and is not one. Otherwise it is written
//!   personal (`Uncategorized`).
//! - A preference is about the person: never a shared Space.
//! - Nothing here ever asks for `Inherit`, which would land in whatever the
//!   default Space is.

use super::MemoryDB;
use crate::shared_space;
use crate::WenlanError;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use wenlan_types::WriteSpaceTarget;

/// What the person has set up that says a Space belongs to a folder, and
/// which Spaces are shared with other people. Read once per night.
#[derive(Debug, Clone, Default)]
pub struct SpaceFacts {
    /// The Spaces shared with other people, by name, with the folder each is
    /// shared through. `None` when the sharing settings could not be read:
    /// then nothing is known to be safe.
    shared: Option<BTreeMap<String, PathBuf>>,
    /// Every Space that has a share folder or a team server, also one nobody
    /// else has joined yet. `None` when the settings could not be read.
    set_up_to_share: Option<BTreeSet<String>>,
    /// Every page shared alone, by id. `None` as above.
    pages_set_up_to_share: Option<BTreeSet<String>>,
    /// Repositories tied to a Space by `wenlan init` / `wenlan repo bind`:
    /// the repository's folder and the Space.
    bindings: Vec<(PathBuf, String)>,
    /// `~/.wenlan/spaces.toml`, the person's folder-to-Space mapping.
    spaces_file: Option<PathBuf>,
    home: Option<PathBuf>,
}

impl SpaceFacts {
    /// Read the facts from the given files. A repository store that cannot
    /// be read gives no bindings (a binding only ever allows a write).
    pub fn read(
        settings: &Path,
        repo_store: &Path,
        spaces_file: Option<&Path>,
        home: Option<&Path>,
    ) -> Self {
        let shared = match shared_space::spaces_shared_with_others(settings) {
            Ok(shared) => Some(shared),
            Err(error) => {
                log::warn!(
                    "[things] the shared Spaces could not be read, so what a night writes stays personal: {error}"
                );
                None
            }
        };
        let bindings = crate::repo_wiki::load_bindings_at(repo_store)
            .unwrap_or_default()
            .into_iter()
            .map(|binding| (PathBuf::from(binding.repo_root), binding.space))
            .collect();
        Self {
            shared,
            set_up_to_share: shared_space::spaces_set_up_to_share(settings).ok(),
            pages_set_up_to_share: shared_space::pages_set_up_to_share(settings).ok(),
            bindings,
            spaces_file: spaces_file.map(Path::to_path_buf),
            home: home.map(Path::to_path_buf),
        }
    }

    /// The facts on this computer.
    pub fn here() -> Self {
        let home = dirs::home_dir();
        let spaces_file = home
            .as_ref()
            .map(|home| wenlan_types::places::Place::SpacesFile.under(home));
        Self::read(
            &shared_space::settings_path(),
            &crate::repo_wiki::store_path(),
            spaces_file.as_deref(),
            home.as_deref(),
        )
    }

    /// A person who shares nothing and has set up no folder.
    pub fn nothing_shared() -> Self {
        Self {
            shared: Some(BTreeMap::new()),
            set_up_to_share: Some(BTreeSet::new()),
            pages_set_up_to_share: Some(BTreeSet::new()),
            ..Self::default()
        }
    }

    /// Every Space counts as shared, and no page is shared by itself.
    #[cfg(test)]
    pub fn spaces_unreadable() -> Self {
        Self {
            pages_set_up_to_share: Some(BTreeSet::new()),
            ..Self::default()
        }
    }

    /// Whether `space` is shared with other people; `None` when that cannot
    /// be told (the settings were unreadable).
    pub fn is_shared(&self, space: &str) -> Option<bool> {
        self.shared
            .as_ref()
            .map(|shared| shared.contains_key(space))
    }

    /// Whether the AI may put text or a title from `other` into a page in
    /// `space`: always within one Space, otherwise only when nobody else
    /// reads the page's Space or can come to: what is written stays in the
    /// page, and whoever joins the share folder later reads it. A Space whose
    /// sharing cannot be read counts as shared.
    /// `page` is the page's id when it exists already. The people one page is
    /// shared with were given that page only, so it takes nothing from another
    /// page, also not from its own Space.
    pub fn may_mix(&self, page: Option<&str>, space: Option<&str>, other: Option<&str>) -> bool {
        let filed = |space: Option<&str>| {
            crate::space_context::normalize_unfiled_space(space.map(str::to_string))
        };
        if page.is_some_and(|page| self.shared_alone(page)) {
            return false;
        }
        let space = filed(space);
        space == filed(other)
            || space.is_none_or(|space| {
                self.set_up_to_share
                    .as_ref()
                    .is_some_and(|spaces| !spaces.contains(&space))
            })
    }

    /// Whether the page with this id is shared on its own; yes when the
    /// sharing settings cannot be read.
    pub fn shared_alone(&self, page: &str) -> bool {
        self.pages_set_up_to_share
            .as_ref()
            .is_none_or(|pages| pages.contains(page))
    }

    /// Every folder the person tied to a Space: repository bindings and
    /// `spaces.toml` mappings.
    pub fn known_folders(&self) -> Vec<PathBuf> {
        self.bindings
            .iter()
            .map(|(folder, _)| folder.clone())
            .chain(self.folder_mappings().into_iter().map(|(folder, _)| folder))
            .collect()
    }

    /// Every `spaces.toml` folder mapping, in the order defined: the folders
    /// that pick a Space before a repository's name does.
    pub fn folder_mappings(&self) -> Vec<(PathBuf, String)> {
        self.spaces_file
            .as_deref()
            .map(|file| wenlan_types::folder_space::mappings(file, self.home.as_deref()))
            .unwrap_or_default()
    }

    /// Repository folders explicitly bound to Spaces.
    pub fn repository_bindings(&self) -> &[(PathBuf, String)] {
        &self.bindings
    }

    /// The registered Space of a folder in the repository `root` (if any), in
    /// the order [`MemoryDB::derived_folder_space`] asks: the repository's
    /// binding, `spaces.toml`, the repository's name. Runs no program.
    pub(crate) fn folder_space(
        &self,
        folder: &Path,
        root: Option<&Path>,
        spaces: &std::collections::BTreeSet<String>,
    ) -> Option<String> {
        let known = |name: &String| spaces.contains(name);
        let bound = root.and_then(|root| {
            let binding = self.bindings.iter().find(|(b, _)| same_path(b, root))?;
            Some(binding.1.clone()).filter(known)
        });
        if bound.is_some() {
            return bound;
        }
        if let Some(mapped) = self.mapped_space(folder) {
            return Some(mapped).filter(known);
        }
        let name = root?.file_name()?.to_string_lossy().into_owned();
        Some(name).filter(known)
    }

    /// The Space `spaces.toml` gives a folder.
    pub fn mapped_space(&self, folder: &Path) -> Option<String> {
        let file = self.spaces_file.as_deref()?;
        wenlan_types::folder_space::mapped_space(folder, file, self.home.as_deref())
    }

    /// Whether the person's own setup puts a conversation that ran in `cwd`
    /// in `space`: its repository is tied to the Space, `spaces.toml` maps
    /// its folder to the Space, its repository's folder is named like the
    /// Space, or it ran inside the folder the Space is shared through.
    pub fn backs(&self, space: &str, cwd: Option<&str>) -> bool {
        let Some(cwd) = cwd.filter(|cwd| !cwd.is_empty()) else {
            return false;
        };
        let cwd_path = Path::new(cwd);
        if let Some(root) = crate::conversation_intake::repo_root_of(cwd) {
            if self
                .bindings
                .iter()
                .any(|(bound, name)| name == space && same_path(bound, Path::new(&root)))
            {
                return true;
            }
        }
        let hint = wenlan_types::folder_space::folder_space_hint(
            cwd_path,
            self.spaces_file.as_deref(),
            self.home.as_deref(),
        );
        // The person's own mapping wins: a folder they mapped to another
        // Space is not this one because its repository is named like it.
        let named = match hint.mapped.as_deref() {
            Some(mapped) => Some(mapped),
            None => hint.repository.as_deref(),
        };
        if named == Some(space) {
            return true;
        }
        self.shared
            .as_ref()
            .and_then(|shared| shared.get(space))
            .is_some_and(|folder| !folder.as_os_str().is_empty() && cwd_path.starts_with(folder))
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    a == b
        || matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)),
                    (Ok(a), Ok(b)) if a == b)
}

/// Where a write that takes the place of a memory goes: exactly where that
/// memory is. A memory with no Space stays with none.
pub fn rewrite_space(old: Option<&str>) -> WriteSpaceTarget {
    match old {
        Some(space) => WriteSpaceTarget::Named(space.to_string()),
        None => WriteSpaceTarget::Uncategorized,
    }
}

/// The conversation a write comes from.
#[derive(Debug, Clone, Copy)]
pub struct Place<'a> {
    pub thing_id: &'a str,
    pub session_id: &'a str,
    /// The Space its label named, or empty.
    pub label: &'a str,
    /// The folder it ran in.
    pub cwd: Option<&'a str>,
}

impl MemoryDB {
    /// The Space a conversation points at, before the sharing check: its
    /// label, else the one its repository's conversation is recorded under,
    /// else its folder's when nobody else reads that one, else the thing's
    /// other conversations'.
    async fn conversation_candidate(
        &self,
        facts: &SpaceFacts,
        place: &Place<'_>,
    ) -> Option<String> {
        if !place.label.is_empty() {
            return Some(place.label.to_string());
        }
        let in_repo = place
            .cwd
            .and_then(crate::conversation_intake::repo_root_of)
            .is_some();
        let recorded = |thing_id: &'_ str| {
            let thing_id = thing_id.to_string();
            async move {
                self.dream_point_space(&thing_id, place.session_id, in_repo)
                    .await
                    .unwrap_or_else(|error| {
                        log::warn!("[things] a Space for {thing_id}: {error}");
                        None
                    })
            }
        };
        // No thing: only what this conversation itself is recorded under.
        if let Some(space) = recorded("").await {
            return Some(space);
        }
        if let Some(cwd) = place.cwd.filter(|cwd| !cwd.is_empty()) {
            if let Some(space) = self
                .derived_folder_space(facts, Path::new(cwd))
                .await
                .filter(|space| facts.is_shared(space) == Some(false))
            {
                return Some(space);
            }
        }
        recorded(place.thing_id).await
    }

    /// Whether a write may go to `space` for a conversation that ran in
    /// `cwd`: any Space not shared with other people, and a shared one only
    /// when the person's setup backs it. With the sharing settings unread,
    /// none.
    async fn space_allowed(&self, facts: &SpaceFacts, space: &str, cwd: Option<&str>) -> bool {
        if facts.shared.is_none() {
            return false;
        }
        let canonical = match self.get_space_without_private_counts(space).await {
            Ok(found) => found.map(|found| found.name),
            Err(_) => None,
        };
        let names = [Some(space), canonical.as_deref()];
        let shared = names
            .iter()
            .flatten()
            .any(|name| facts.is_shared(name) == Some(true));
        if !shared {
            return true;
        }
        // Reads folders and runs `git`: not on the async thread.
        let facts = facts.clone();
        let names: Vec<String> = names.iter().flatten().map(|n| n.to_string()).collect();
        let cwd = cwd.map(str::to_string);
        tokio::task::spawn_blocking(move || {
            names.iter().any(|name| facts.backs(name, cwd.as_deref()))
        })
        .await
        .unwrap_or(false)
    }

    /// Resolve a tool memory's working folder without falling back to a default.
    pub async fn derived_folder_space(&self, facts: &SpaceFacts, cwd: &Path) -> Option<String> {
        let facts_copy = facts.clone();
        let path = cwd.to_path_buf();
        let candidates = tokio::task::spawn_blocking(move || {
            let root = crate::conversation_intake::repo_root_of(&path.to_string_lossy());
            let binding = root.as_ref().and_then(|root| {
                facts_copy
                    .bindings
                    .iter()
                    .find(|(bound, _)| same_path(bound, Path::new(root)))
                    .map(|(_, name)| name.clone())
            });
            let hint = wenlan_types::folder_space::folder_space_hint(
                &path,
                facts_copy.spaces_file.as_deref(),
                facts_copy.home.as_deref(),
            );
            [
                (binding, false),
                (hint.mapped, true),
                (hint.repository, false),
            ]
        })
        .await
        .ok()?;
        for (name, mapping) in candidates {
            let Some(name) = name else { continue };
            match self.get_space_without_private_counts(&name).await {
                Ok(Some(space)) => {
                    return self
                        .space_allowed(facts, &space.name, cwd.to_str())
                        .await
                        .then_some(space.name);
                }
                // The person's own mapping wins over a repository's name
                // (`SpaceFacts::backs`): a mapping to a Space that is gone
                // picks nothing rather than a Space it did not name.
                _ if mapping => return None,
                _ => {}
            }
        }
        None
    }

    /// The Space of a new memory a night keeps from a conversation (a point,
    /// a tool problem, a lesson), and the Space it names, if any. Never
    /// `Inherit`.
    pub async fn derived_conversation_space(
        &self,
        facts: &SpaceFacts,
        place: &Place<'_>,
    ) -> (WriteSpaceTarget, Option<String>) {
        let space = match self.conversation_candidate(facts, place).await {
            Some(space) => Some(space),
            None => match self.get_default_space().await {
                Ok(default) => default.map(|space| space.name),
                Err(error) => {
                    log::warn!("[things] the default Space could not be read: {error}");
                    None
                }
            },
        };
        let Some(space) = space else {
            return (WriteSpaceTarget::Uncategorized, None);
        };
        if self.space_allowed(facts, &space, place.cwd).await {
            (WriteSpaceTarget::Named(space.clone()), Some(space))
        } else {
            log::info!(
                "[things] nothing the person set up ties this conversation to the shared Space {space}, so what it settled is kept personal"
            );
            (WriteSpaceTarget::Uncategorized, None)
        }
    }

    /// The Space of a preference: none. What the person said once about how
    /// they like to work applies in all their own projects, so it is kept
    /// outside every Space (never in a shared one, never guessed), and is
    /// given to the person's own AI tools in every Space (UX-CHAT-5).
    pub fn derived_preference_space(&self) -> WriteSpaceTarget {
        WriteSpaceTarget::Uncategorized
    }

    /// Where an old night point with no Space is filed: the Space its thing's
    /// other conversations are all in, unless that is shared with other
    /// people and nothing the person set up backs it for this conversation.
    pub async fn derived_filing_space(
        &self,
        facts: &SpaceFacts,
        thing_id: &str,
        session_id: &str,
    ) -> Result<Option<String>, WenlanError> {
        let Some(space) = self.dream_point_space(thing_id, session_id, false).await? else {
            return Ok(None);
        };
        let cwd = self.session_cwd(session_id).await?;
        Ok(self
            .space_allowed(facts, &space, cwd.as_deref())
            .await
            .then_some(space))
    }

    /// The folder a conversation ran in, as it was recorded.
    async fn session_cwd(&self, session_id: &str) -> Result<Option<String>, WenlanError> {
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT cwd FROM agent_sessions WHERE id = ?1",
                libsql::params![session_id],
            )
            .await
            .map_err(|e| WenlanError::VectorDb(format!("session cwd: {e}")))?;
        Ok(
            match rows
                .next()
                .await
                .map_err(|e| WenlanError::VectorDb(format!("session cwd row: {e}")))?
            {
                Some(row) => row.get::<Option<String>>(0).unwrap_or(None),
                None => None,
            },
        )
    }
}
