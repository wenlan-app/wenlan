// SPDX-License-Identifier: Apache-2.0
//! Two of one person's libraries that never met, before they are brought
//! together: the person is asked once, and sees how much each one holds.
//!
//! A library is known by the ids of its members in `space.json`: every
//! computer of it carries one of them. This Wenlan keeps the ids of the
//! libraries it belongs to or once did, and of those the person said yes to
//! ([`SettingsStore::met`]). Only a library with none of these ids is a
//! question, whatever its pages look like.

use std::collections::{BTreeSet, HashSet};
use std::path::Path;

use wenlan_types::shared_space::{LibraryHolds, TwoLibraries};

use super::{change_settings, folder_for, own_shares, read_settings, read_space_file, version};
use super::{memories, rules, skills, Scope, SettingsStore};
use crate::db::MemoryDB;
use crate::error::WenlanError;

/// What a caller is told that did not ask the person.
pub(super) const ASKS_FIRST: &str = "This place already holds another library, and this computer \
    has pages too. Nothing was sent. Stop syncing here if it is on, then set it up again: Wenlan \
    asks you once before it brings the two together.";

impl SettingsStore {
    fn knows(&self, library: &BTreeSet<String>) -> bool {
        let mine = self.library.iter().map(|share| &share.member_id);
        mine.chain(&self.met).any(|id| library.contains(id))
    }
}

/// The ids of the library in this folder, none when it holds no library. A
/// cloud drive can bring the files before the list of members, and each
/// member's files lie under their id.
fn ids_in(folder: &Path) -> Result<BTreeSet<String>, WenlanError> {
    if let Some(file) = read_space_file(folder)? {
        return Ok(file.members.into_iter().map(|member| member.id).collect());
    }
    let members = version::sub_dirs(&folder.join(version::MEMBERS_DIR));
    Ok(members.into_iter().map(|(id, _)| id).collect())
}

async fn ids_at(chosen: &Path) -> Result<BTreeSet<String>, WenlanError> {
    let folder = folder_for(&Scope::Library, &chosen.to_string_lossy());
    blocking(move || ids_in(&folder)).await
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, WenlanError> + Send + 'static,
) -> Result<T, WenlanError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| WenlanError::Generic(format!("shared folder task: {error}")))?
}

/// Whether `chosen` holds a library this computer belongs to, or did.
pub async fn knows_library(settings_path: &Path, chosen: &Path) -> Result<bool, WenlanError> {
    Ok(read_settings(settings_path)?.knows(&ids_at(chosen).await?))
}

/// The person said yes to [`TwoLibraries::library`]. Counts only while that
/// library is the one in `chosen`.
pub async fn agree_to_library(
    settings_path: &Path,
    chosen: &Path,
    library: &str,
) -> Result<(), WenlanError> {
    if !ids_at(chosen).await?.contains(library) {
        return Ok(());
    }
    change_settings(settings_path, |store| {
        (store.met.insert(library.to_owned()), ())
    })
}

/// The library in `chosen` and the one here, when they never were one and
/// this computer has pages. `None` when there is nothing to ask. `rules_here`
/// is how many rules and skills this computer has, `None` while they do not
/// travel with the library.
pub async fn two_libraries(
    db: &MemoryDB,
    settings_path: &Path,
    chosen: &Path,
    rules_here: Option<(usize, usize)>,
) -> Result<Option<TwoLibraries>, WenlanError> {
    let ids = ids_at(chosen).await?;
    let Some(library) = ids.first().cloned() else {
        return Ok(None);
    };
    if read_settings(settings_path)?.knows(&ids) {
        return Ok(None);
    }
    let (own_spaces, own_pages) = own_shares(settings_path)?;
    let personal: HashSet<String> = db.personal_rule_page_ids().await?.into_iter().collect();
    let mut here = LibraryHolds::default();
    // The text of an archived page travels too.
    for (status, count) in [
        ("active", &mut here.pages),
        ("archived", &mut here.archived),
    ] {
        let pages = db.list_pages_by_space(status, None, 1_000_000, 0).await?;
        let travels = pages.iter().filter(|page| {
            let space = page.space.as_deref();
            !own_pages.contains(&page.id)
                && !personal.contains(&page.id)
                && !space.is_some_and(|space| own_spaces.contains(space))
        });
        *count = travels.count();
    }
    if here.pages + here.archived == 0 {
        return Ok(None);
    }
    here.memories = memories::how_many_here(db, &own_spaces).await?;
    (here.rules, here.skills) = rules_here.unwrap_or_default();
    let folder = folder_for(&Scope::Library, &chosen.to_string_lossy());
    let there = blocking(move || holds(&folder, rules_here.is_some())).await?;
    // Git brings all of it or nothing. A cloud drive may still bring the
    // pages, so there an empty look says nothing.
    let whole = crate::github_folder::library::repository_of(chosen).is_some();
    if whole && there == LibraryHolds::default() {
        return Ok(None);
    }
    Ok(Some(TwoLibraries {
        library,
        here,
        there,
    }))
}

fn holds(folder: &Path, with_rules: bool) -> Result<LibraryHolds, WenlanError> {
    let read = version::read_folder(folder);
    let mut holds = LibraryHolds {
        arriving: read.skipped > 0,
        memories: memories::how_many_in(folder),
        ..LibraryHolds::default()
    };
    for head in read.pages.values().filter_map(|all| version::head(all)) {
        let winner = head.winner;
        if !winner.meta.archived {
            holds.pages += 1;
        } else if !winner.is_delete_marker() {
            holds.archived += 1;
        }
    }
    if with_rules {
        holds.rules = rules::how_many_in(folder)?;
        holds.skills = skills::how_many_in(folder)?;
    }
    Ok(holds)
}
