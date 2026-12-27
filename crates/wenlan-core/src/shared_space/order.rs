// SPDX-License-Identifier: Apache-2.0
//! The person's own order for the app's list of Spaces and folders, the same
//! on each of their own computers through the library folder.
//!
//! ```text
//! <engine>/members/<member>/order/sidebar/<sha256>.wlv
//! ```
//!
//! A version is written like one of [`rules`](super::rules); its text is a
//! [`SidebarOrder`] as JSON. A Space has its own id on each computer, so the
//! library's order names it instead: `space:<name>`.
//!
//! The whole order is one arrangement, so two are never put together: the
//! one that reached the folder last wins, and a computer that joins takes the
//! library's. A Space that has not arrived here yet keeps its place in the
//! library's order until it does.

use std::collections::HashMap;
use std::path::Path;

use wenlan_types::sidebar_order::SidebarOrder;

use super::rules::{read_versions, write_text};
use super::version::{head_of, ORDER_DIR};
use super::{share_settings_at, Scope, ShareSettings, LIBRARY_KEY};
use crate::db::MemoryDB;
use crate::error::WenlanError;
use crate::sidebar_order;

const SIDEBAR: &str = "sidebar";
const SPACE: &str = "space:";

/// The order here after the last pass, as the library writes it.
type Held = Option<SidebarOrder>;

fn held_key() -> String {
    format!("shared_space.held_order:{LIBRARY_KEY}")
}

/// Put the order here and the library folder in step. Does nothing when this
/// computer shares no library, or its folder is not there.
pub async fn exchange(db: &MemoryDB, settings_path: &Path) -> Result<(), WenlanError> {
    let Some(settings) = share_settings_at(settings_path, &Scope::Library)? else {
        return Ok(());
    };
    let folder = super::library::engine_folder(Path::new(&settings.folder));
    if settings.read_only || !matches!(super::read_space_file(&folder), Ok(Some(_))) {
        return Ok(());
    }
    super::forget_held_of_other_folder(db, &held_key(), &folder).await?;
    // "{}", which starts over, is no order this wrote.
    let held: Held = db
        .get_app_metadata(&held_key())
        .await?
        .filter(|raw| raw != "{}")
        .and_then(|raw| serde_json::from_str(&raw).ok());
    let spaces = Spaces::new(
        db.list_spaces_without_private_counts()
            .await?
            .into_iter()
            .map(|space| (space.id, space.name)),
    );
    let here = sidebar_order::load(db).await?;
    let (seen, before) = (here.clone(), held.clone());
    let (held, take) = tokio::task::spawn_blocking(move || {
        let mut held = held;
        pass(&settings, &folder, &spaces, &here, &mut held).map(|take| (held, take))
    })
    .await
    .map_err(|error| WenlanError::Generic(format!("shared folder task: {error}")))??;
    if let Some(order) = take {
        // Moved here just now: the next pass sends that.
        if sidebar_order::load(db).await? != seen {
            return Ok(());
        }
        sidebar_order::save(db, &order).await?;
    }
    if held != before {
        db.set_app_metadata(&held_key(), &serde_json::to_string(&held)?)
            .await?;
    }
    Ok(())
}

/// The Spaces here, by id and by name.
struct Spaces {
    names: HashMap<String, String>,
    ids: HashMap<String, String>,
}

impl Spaces {
    fn new(spaces: impl Iterator<Item = (String, String)>) -> Self {
        let names: HashMap<_, _> = spaces.collect();
        let ids = names.iter().map(|(id, name)| (name.clone(), id.clone()));
        Self {
            ids: ids.collect(),
            names,
        }
    }

    /// `order` with every Space looked up in `known`; one not in there is
    /// left out.
    fn looked_up(order: &SidebarOrder, known: &HashMap<String, String>) -> SidebarOrder {
        let rows = |keys: &Vec<String>| {
            keys.iter()
                .filter_map(|key| match key.strip_prefix(SPACE) {
                    Some(space) => known.get(space).map(|other| format!("{SPACE}{other}")),
                    None => Some(key.clone()),
                })
                .collect::<Vec<_>>()
        };
        SidebarOrder {
            shown: order.shown.as_ref().map(rows),
            more: rows(&order.more),
            inside: order.inside.clone(),
        }
    }

    /// The order here as the library writes it.
    fn as_library(&self, here: &SidebarOrder) -> SidebarOrder {
        Self::looked_up(here, &self.names)
    }

    fn as_here(&self, order: &SidebarOrder) -> SidebarOrder {
        Self::looked_up(order, &self.ids)
    }

    /// Whether the library's `key` is a Space this computer does not have.
    fn missing(&self, key: &str) -> bool {
        key.strip_prefix(SPACE)
            .is_some_and(|name| !self.ids.contains_key(name))
    }

    /// `mine` with the rows of `library` for Spaces that are not here put
    /// back, each after the row it followed.
    fn with_missing(&self, mut mine: SidebarOrder, library: &SidebarOrder) -> SidebarOrder {
        let put_back = |mine: &mut Vec<String>, theirs: &[String]| {
            let mut after: Option<&String> = None;
            for key in theirs {
                if self.missing(key) {
                    let at = after
                        .and_then(|row| mine.iter().position(|other| other == row))
                        .map_or(if after.is_none() { 0 } else { mine.len() }, |at| at + 1);
                    mine.insert(at, key.clone());
                }
                after = Some(key);
            }
        };
        if let (Some(mine), Some(theirs)) = (&mut mine.shown, &library.shown) {
            put_back(mine, theirs);
        }
        put_back(&mut mine.more, &library.more);
        mine
    }
}

/// What the order here should change to, if anything.
fn pass(
    settings: &ShareSettings,
    folder: &Path,
    spaces: &Spaces,
    here: &SidebarOrder,
    held: &mut Held,
) -> Result<Option<SidebarOrder>, WenlanError> {
    let known = |id: &str| (id == SIDEBAR).then_some(());
    let read = read_versions(folder, ORDER_DIR, known)?;
    if !read.unread.is_empty() {
        return Ok(None);
    }
    let versions = read.parts.get(&()).map(Vec::as_slice).unwrap_or_default();
    let mine = spaces.as_library(here);
    let Some(head) = head_of(versions) else {
        // A list never arranged is no order.
        if mine != SidebarOrder::default() {
            write(settings, folder, &mine, Vec::new())?;
            *held = Some(mine);
        }
        return Ok(None);
    };
    let library: SidebarOrder = serde_json::from_str(&head.winner.file.text)?;
    if held.as_ref().is_some_and(|held| *held != mine) {
        let order = spaces.with_missing(mine.clone(), &library);
        if order != library {
            let replaced = head.leaves.iter().map(|leaf| leaf.sha.clone()).collect();
            write(settings, folder, &order, replaced)?;
        }
        *held = Some(mine);
        return Ok(None);
    }
    let take = spaces.as_here(&library);
    *held = Some(spaces.as_library(&take));
    Ok((take != *here).then_some(take))
}

fn write(
    settings: &ShareSettings,
    folder: &Path,
    order: &SidebarOrder,
    parents: Vec<String>,
) -> Result<(), WenlanError> {
    let text = serde_json::to_string(order)?;
    write_text(settings, folder, ORDER_DIR, SIDEBAR, parents, text).map(|_| ())
}

#[cfg(test)]
#[path = "order_test.rs"]
mod tests;
