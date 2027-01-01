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
//! so the library's order names it instead: `space:<name>`. A Space's folder
//! can have another name there too (`space_names`), so a folder in it is
//! written as `<the Space's own name>/<folder>`.
//!
//! The order the person moved last wins, whole, whichever computer reached
//! the folder first. Only a move counts: a Space or folder that is renamed or
//! deleted changes the order where that happened, and goes along with the
//! next move. What only one side has, a row or the order inside a folder,
//! keeps its place and goes along too.

use std::collections::HashMap;
use std::path::Path;

use wenlan_types::sidebar_order::SidebarOrder;

use super::rules::{read_versions, write_text};
use super::version::ORDER_DIR;
use super::{share_settings_at, Scope};
use crate::db::MemoryDB;
use crate::error::WenlanError;
use crate::sidebar_order::{self, Moved};

const SIDEBAR: &str = "sidebar";
const SPACE: &str = "space:";

/// Put the order here and the library's in step. The caller decides whether
/// the order goes along yet.
pub async fn exchange(db: &MemoryDB, settings_path: &Path) -> Result<(), WenlanError> {
    let Some(settings) = share_settings_at(settings_path, &Scope::Library)? else {
        return Ok(());
    };
    let folder = &super::library::engine_folder(Path::new(&settings.folder));
    if settings.read_only || !matches!(super::read_space_file(folder), Ok(Some(_))) {
        return Ok(());
    }
    let here = sidebar_order::load_moved(db).await?;
    let at = folder.to_path_buf();
    let library = tokio::task::spawn_blocking(move || newest(&at))
        .await
        .map_err(|error| WenlanError::Generic(format!("shared folder task: {error}")))??;
    if library.is_none() && here.at == 0 {
        return Ok(());
    }
    let library = library.unwrap_or_default();
    let pages = crate::config::load_config().knowledge_path_or_default();
    let folders = crate::space_folders::given(&pages)?;
    let spaces = Spaces::new(
        db.list_spaces_without_private_counts()
            .await?
            .into_iter()
            .map(|space| (space.id, space.name)),
    )
    .in_folders(&folders);
    if here.mark() > library.mark() {
        let order = spaces.as_library(&here.order, &library.order);
        let text = serde_json::to_string(&Moved { order, ..here })?;
        let none = Default::default();
        write_text(
            &settings,
            folder,
            ORDER_DIR,
            SIDEBAR,
            Vec::new(),
            text,
            none,
        )?;
        return Ok(());
    }
    let order = spaces.as_here(&library, &here);
    let more = library.mark() != here.mark() && spaces.has_more(&here.order, &library.order);
    let mut taken = Moved { order, ..library };
    if more {
        // What only this computer had goes to the others with the next pass,
        // right after the move it joins, so a real move made since still wins.
        taken.at += 1;
        taken.id = uuid::Uuid::new_v4().to_string();
    }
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
        .filter_map(|version| serde_json::from_str::<Moved>(&version.file.text).ok())
        .max_by(|one, other| one.mark().cmp(&other.mark())))
}

/// The Spaces here, by id and by name.
struct Spaces {
    names: HashMap<String, String>,
    ids: HashMap<String, String>,
    /// A Space's folder here and as the library writes it, where they differ.
    sent: HashMap<String, String>,
    taken_in: HashMap<String, String>,
}

impl Spaces {
    fn new(spaces: impl Iterator<Item = (String, String)>) -> Self {
        let names: HashMap<_, _> = spaces.collect();
        let ids = names.iter().map(|(id, name)| (name.clone(), id.clone()));
        Self {
            ids: ids.collect(),
            names,
            sent: HashMap::new(),
            taken_in: HashMap::new(),
        }
    }

    fn in_folders(mut self, given: &crate::space_names::Given) -> Self {
        for (here, there) in given.own_and_plain() {
            self.taken_in.insert(there.clone(), here.clone());
            self.sent.insert(here, there);
        }
        self
    }

    /// The order here as the library writes it. The library's Spaces that
    /// are not in it keep their place: one may have arrived just now, after
    /// the person's move.
    fn as_library(&self, here: &SidebarOrder, library: &SidebarOrder) -> SidebarOrder {
        let mut order = renamed(looked_up(here, &self.names), &self.sent);
        keep_places(&mut order, library, |key| key.starts_with(SPACE));
        keep_inside(&mut order, library);
        order
    }

    /// Whether the order here has a place the library's lacks: a row that was
    /// not there yet, or the order inside a folder.
    fn has_more(&self, here: &SidebarOrder, library: &SidebarOrder) -> bool {
        let here = renamed(looked_up(here, &self.names), &self.sent);
        let rows = here.shown.iter().flatten().chain(&here.more);
        rows.into_iter().any(|key| !has_row(library, key))
            || here
                .inside
                .keys()
                .any(|path| !library.inside.contains_key(path))
    }

    /// What the order here becomes with the library's.
    fn as_here(&self, library: &Moved, here: &Moved) -> SidebarOrder {
        let theirs = renamed(looked_up(&library.order, &self.ids), &self.taken_in);
        if library.mark() == here.mark() {
            // The same move. Only a Space that arrived since is new, or what
            // `as_library` kept.
            let mut order = here.order.clone();
            keep_places(&mut order, &theirs, |key| key.starts_with(SPACE));
            keep_inside(&mut order, &theirs);
            return order;
        }
        let mut order = theirs;
        keep_places(&mut order, &here.order, |key| {
            key.strip_prefix(SPACE)
                .is_none_or(|id| self.names.contains_key(id))
        });
        keep_inside(&mut order, &here.order);
        order
    }
}

/// Puts the orders inside folders that `order` has none for into it.
fn keep_inside(order: &mut SidebarOrder, other: &SidebarOrder) {
    for (path, names) in &other.inside {
        let inside = order.inside.entry(path.clone());
        inside.or_insert_with(|| names.clone());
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

/// `order` with the folder each path starts in called as `names` says.
fn renamed(mut order: SidebarOrder, names: &HashMap<String, String>) -> SidebarOrder {
    if names.is_empty() {
        return order;
    }
    let inside = std::mem::take(&mut order.inside).into_iter();
    order.inside = inside
        .map(|(path, inside)| {
            let (first, rest) = path.split_at(path.find('/').unwrap_or(path.len()));
            let path = names.get(first).map(|name| format!("{name}{rest}"));
            (path.unwrap_or_else(|| format!("{first}{rest}")), inside)
        })
        .collect();
    order
}

fn has_row(order: &SidebarOrder, key: &String) -> bool {
    order.more.contains(key) || order.shown.iter().flatten().any(|row| row == key)
}

/// Puts the rows of `other` that `order` lacks and `wanted` asks for into
/// `order`, each after the row it follows in `other`.
fn keep_places(order: &mut SidebarOrder, other: &SidebarOrder, wanted: impl Fn(&str) -> bool) {
    let mut before: Option<&String> = None;
    for key in other.shown.iter().flatten() {
        if wanted(key) && !has_row(order, key) {
            let rows = order.shown.get_or_insert_default();
            let at = before.map_or(0, |before| {
                let found = rows.iter().position(|row| row == before);
                found.map_or(rows.len(), |at| at + 1)
            });
            rows.insert(at, key.clone());
        }
        if order.shown.iter().flatten().any(|row| row == key) {
            before = Some(key);
        }
    }
    // Under More the app shows no order of its own.
    for key in &other.more {
        if wanted(key) && !has_row(order, key) {
            order.more.push(key.clone());
        }
    }
}

#[cfg(test)]
#[path = "order_test.rs"]
mod tests;
