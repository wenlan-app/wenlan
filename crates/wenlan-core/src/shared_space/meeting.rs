// SPDX-License-Identifier: Apache-2.0
//! Two of one person's libraries that never met, before they are brought
//! together: the person is asked once, and sees how much each one holds.

use std::collections::HashSet;
use std::path::Path;

use wenlan_types::shared_space::{LibraryHolds, TwoLibraries};

use super::{library, memories, own_shares, read_held, rules, share_settings_at, skills, version};
use super::{Scope, LIBRARY_KEY};
use crate::db::MemoryDB;
use crate::error::WenlanError;

/// The library in `chosen` and the one here, when both have pages and they
/// never were one. `None` when there is nothing to ask: one of the two has no
/// pages, every page here is there already, or this computer synced with that
/// library before. `rules_here` is how many rules and skills this computer
/// has, `None` while they do not travel with the library.
pub async fn two_libraries(
    db: &MemoryDB,
    settings_path: &Path,
    chosen: &Path,
    rules_here: Option<(usize, usize)>,
) -> Result<Option<TwoLibraries>, WenlanError> {
    let share = share_settings_at(settings_path, &Scope::Library)?;
    if share.is_some_and(|share| Path::new(&share.folder) == chosen) {
        return Ok(None);
    }
    let (own_spaces, own_pages) = own_shares(settings_path)?;
    let personal: HashSet<String> = db.personal_rule_page_ids().await?.into_iter().collect();
    let mut pages_here = db.list_pages_by_space("active", None, 1_000_000, 0).await?;
    pages_here.retain(|page| {
        let space = page.space.as_deref();
        !own_pages.contains(&page.id)
            && !personal.contains(&page.id)
            && !space.is_some_and(|space| own_spaces.contains(space))
    });
    if pages_here.is_empty() {
        return Ok(None);
    }
    let folder = library::engine_folder(chosen);
    let (pages, memories_there, rules_there) = tokio::task::spawn_blocking(move || {
        let rules_there = rules_here
            .map(|_| {
                Ok::<_, WenlanError>((rules::how_many_in(&folder)?, skills::how_many_in(&folder)?))
            })
            .transpose()?;
        let pages = version::read_folder(&folder).pages;
        Ok::<_, WenlanError>((pages, memories::how_many_in(&folder), rules_there))
    })
    .await
    .map_err(|error| WenlanError::Generic(format!("shared folder task: {error}")))??;
    let pages_there = pages
        .values()
        .filter(|versions| version::head(versions).is_some_and(|head| !head.winner.meta.archived))
        .count();
    if pages_there == 0 || pages_here.iter().all(|page| pages.contains_key(&page.id)) {
        return Ok(None);
    }
    // A version this computer was in step with is there: it is the same
    // library, left for a while.
    let met = read_held(db, LIBRARY_KEY).await?.iter().any(|(id, held)| {
        let versions = pages.get(id).into_iter().flatten();
        versions.into_iter().any(|version| version.sha == held.sha)
    });
    if met {
        return Ok(None);
    }
    let holds = |pages: usize, memories: usize, rules: Option<(usize, usize)>| LibraryHolds {
        pages,
        memories,
        rules: rules.map_or(0, |(rules, _)| rules),
        skills: rules.map_or(0, |(_, skills)| skills),
    };
    let memories_here = memories::how_many_here(db, &own_spaces).await?;
    Ok(Some(TwoLibraries {
        here: holds(pages_here.len(), memories_here, rules_here),
        there: holds(pages_there, memories_there, rules_there),
    }))
}
