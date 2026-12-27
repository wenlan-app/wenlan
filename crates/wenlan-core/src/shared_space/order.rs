// SPDX-License-Identifier: Apache-2.0
//! The person's own order for the app's list of Spaces and folders, the same
//! on each of their own computers through the library folder.
//!
//! ```text
//! <engine>/members/<member>/order/sidebar/<sha256>.wlv
//! ```
//!
//! A version is written like one of [`rules`](super::rules), without parents;
//! its text is a [`Moved`] as JSON. A Space has its own id on each computer,
//! so the library's order names it instead: `space:<name>`.
//!
//! The order the person moved last wins, whole, whichever computer reached
//! the folder first. Only a move counts: a Space or folder that is renamed or
//! deleted changes the order where that happened, and goes along with the
//! next move. Rows one side does not have keep their place on the other.

use std::collections::HashMap;
use std::path::Path;

use wenlan_types::sidebar_order::SidebarOrder;

use super::rules::{read_versions, write_text};
use super::version::ORDER_DIR;
use super::ShareSettings;
use crate::db::MemoryDB;
use crate::error::WenlanError;
use crate::sidebar_order::{self, Moved};

const SIDEBAR: &str = "sidebar";
const SPACE: &str = "space:";

/// Put the order here and the library's in step.
pub(super) async fn exchange(
    db: &MemoryDB,
    settings: &ShareSettings,
    folder: &Path,
) -> Result<(), WenlanError> {
    let here = sidebar_order::load_moved(db).await?;
    let at = folder.to_path_buf();
    let library = tokio::task::spawn_blocking(move || newest(&at))
        .await
        .map_err(|error| WenlanError::Generic(format!("shared folder task: {error}")))??;
    if library.is_none() && here.at == 0 {
        return Ok(());
    }
    let library = library.unwrap_or_default();
    let spaces = Spaces::new(
        db.list_spaces_without_private_counts()
            .await?
            .into_iter()
            .map(|space| (space.id, space.name)),
    );
    if here.at > library.at {
        let order = spaces.as_library(&here.order, &library.order);
        let text = serde_json::to_string(&Moved { at: here.at, order })?;
        write_text(settings, folder, ORDER_DIR, SIDEBAR, Vec::new(), text)?;
        return Ok(());
    }
    let order = spaces.as_here(&library, &here);
    let taken = Moved {
        at: library.at,
        order,
    };
    if taken != here {
        sidebar_order::take(db, &here, &taken).await?;
    }
    Ok(())
}

/// The order in the folder that was moved last. One that cannot be read is
/// left out until it can be.
fn newest(folder: &Path) -> Result<Option<Moved>, WenlanError> {
    let known = |id: &str| (id == SIDEBAR).then_some(());
    let read = read_versions(folder, ORDER_DIR, known)?;
    Ok(read
        .parts
        .into_values()
        .flatten()
        .filter_map(|version| {
            let moved: Moved = serde_json::from_str(&version.file.text).ok()?;
            Some((moved, version.sha))
        })
        .max_by(|(one, sha), (other, other_sha)| (one.at, sha).cmp(&(other.at, other_sha)))
        .map(|(moved, _)| moved))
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

    /// The order here as the library writes it. The library's Spaces that
    /// are not here keep their place.
    fn as_library(&self, here: &SidebarOrder, library: &SidebarOrder) -> SidebarOrder {
        let mut order = looked_up(here, &self.names);
        keep_places(&mut order, library, |key| {
            key.strip_prefix(SPACE)
                .is_some_and(|name| !self.ids.contains_key(name))
        });
        order
    }

    /// What the order here becomes with the library's.
    fn as_here(&self, library: &Moved, here: &Moved) -> SidebarOrder {
        let theirs = looked_up(&library.order, &self.ids);
        if library.at == here.at {
            // The same move. Only a Space that arrived since is new.
            let mut order = here.order.clone();
            keep_places(&mut order, &theirs, |key| key.starts_with(SPACE));
            return order;
        }
        let mut order = theirs;
        keep_places(&mut order, &here.order, |key| {
            key.strip_prefix(SPACE)
                .is_none_or(|id| self.names.contains_key(id))
        });
        for (path, names) in &here.order.inside {
            let inside = order.inside.entry(path.clone());
            inside.or_insert_with(|| names.clone());
        }
        order
    }
}

/// `order` with every Space looked up in `known`; one not in there is left
/// out.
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

/// Puts the rows of `other` that `order` lacks and `wanted` asks for into
/// `order`, each after the row it follows in `other`.
fn keep_places(order: &mut SidebarOrder, other: &SidebarOrder, wanted: impl Fn(&str) -> bool) {
    let has = |order: &SidebarOrder, key: &String| {
        order.more.contains(key) || order.shown.iter().flatten().any(|row| row == key)
    };
    let mut before: Option<&String> = None;
    for key in other.shown.iter().flatten() {
        if wanted(key) && !has(order, key) {
            let rows = order.shown.get_or_insert_default();
            let at = before.map_or(0, |before| {
                let found = rows.iter().position(|row| row == before);
                found.map_or(rows.len(), |at| at + 1)
            });
            rows.insert(at, key.clone());
        }
        before = Some(key);
    }
    // Under More the app shows no order of its own.
    for key in &other.more {
        if wanted(key) && !has(order, key) {
            order.more.push(key.clone());
        }
    }
}

#[cfg(test)]
#[path = "order_test.rs"]
mod tests;
