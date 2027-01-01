// SPDX-License-Identifier: Apache-2.0
//! In a whole library (UX-ANYWHERE-25) a Space has one folder for all it
//! holds, `spaces/<folder>`, with its pages, rules and skills in it. Which
//! folder is a Space's is written down once, in the library's own `.wenlan`:
//!
//! ```text
//! .wenlan/spaces.json   {"spaces": {"Plan": "Plan", "plan": "plan 2"}, "teams": {}}
//! ```
//!
//! So a Space that is made later never takes the folder of another one, and
//! every kind of thing finds the same folder. A library from before has no
//! such list: there [`folder_name`] says it, as it always did.
//!
//! The list is about this computer. Two computers can have given one Space
//! different folders, so what they send each other names the Space.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use crate::error::WenlanError;
use crate::space_folders::{folder_name, key, unique};

const FILE: &str = "spaces.json";
const FORMAT: u32 = 1;

/// One change of the list at a time.
static CHANGING: Mutex<()> = Mutex::new(());

fn changing() -> MutexGuard<'static, ()> {
    CHANGING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The folders given out in a library.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Given {
    #[serde(default)]
    pub format: u32,
    /// A Space's folder by its name; `<team's folder>/<name>` for a team's.
    #[serde(default)]
    pub spaces: BTreeMap<String, String>,
    /// A team's folder by its name, as [`key`] spells it.
    #[serde(default)]
    pub teams: BTreeMap<String, String>,
}

impl Given {
    /// The folder of a Space that is the person's own.
    pub(crate) fn own(&self, space: &str) -> Option<&String> {
        self.spaces
            .get(space)
            .filter(|folder| !folder.contains('/'))
    }

    /// Each Space's folder that isn't called what its name alone would give,
    /// with that plain name beside it.
    pub(crate) fn own_and_plain(&self) -> impl Iterator<Item = (String, String)> + '_ {
        let own = self.spaces.iter().filter(|(_, at)| !at.contains('/'));
        own.map(|(space, folder)| (folder.clone(), folder_name(space)))
            .filter(|(folder, plain)| folder != plain)
    }

    /// Every folder that is some other Space's or a team's.
    fn taken_beside(&self, space: &str) -> BTreeSet<String> {
        let others = self.spaces.iter().filter(|(name, _)| *name != space);
        others
            .map(|(_, folder)| folder.split('/').next().unwrap_or_default())
            .chain(self.teams.values().map(String::as_str))
            .map(key)
            .collect()
    }
}

fn is_library(root: &Path) -> bool {
    root.join(".wenlan")
        .join(crate::export::knowledge::LAYOUT_FILE)
        .exists()
}

fn file(library: &Path) -> PathBuf {
    library.join(".wenlan").join(FILE)
}

/// The list of `library`, empty before anything was given out. One that can't
/// be read, or that a newer Wenlan wrote, is an error: guessing could put two
/// Spaces in one folder.
pub fn read(library: &Path) -> Result<Given, WenlanError> {
    let bytes = match std::fs::read(file(library)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Given::default()),
        Err(error) => return Err(error.into()),
    };
    let given: Given = serde_json::from_slice(&bytes)?;
    if given.format > FORMAT {
        return Err(WenlanError::Validation("space_folders_from_newer".into()));
    }
    Ok(given)
}

fn write(library: &Path, before: &Given, given: Given) -> Result<(), WenlanError> {
    if *before == given {
        return Ok(());
    }
    let given = Given {
        format: FORMAT,
        ..given
    };
    let path = file(library);
    let mut staged = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(library))?;
    std::io::Write::write_all(&mut staged, &serde_json::to_vec_pretty(&given)?)?;
    staged.as_file().sync_all()?;
    staged.persist(&path).map_err(|error| error.error)?;
    Ok(())
}

/// Folders in the library's `pages` itself, whose names no Space takes.
fn beside(library: &Path) -> Result<Vec<String>, WenlanError> {
    crate::export::knowledge::folders_beside_spaces(&library.join("pages"))
}

/// The folder for `space` when the list has none for it yet.
fn free_folder(library: &Path, given: &Given, space: &str) -> Result<String, WenlanError> {
    let mut taken = given.taken_beside(space);
    taken.extend(beside(library)?.iter().map(|name| key(name)));
    Ok(unique(folder_name(space), &taken))
}

/// The name of `space`'s folder in `<root>/spaces`, without giving one out.
pub fn folder_of(root: &Path, space: &str) -> Result<String, WenlanError> {
    if !is_library(root) {
        return Ok(folder_name(space));
    }
    let given = read(root)?;
    match given.own(space) {
        Some(folder) => Ok(folder.clone()),
        None => free_folder(root, &given, space),
    }
}

/// [`folder_of`], written down before something is put in it.
pub fn give(root: &Path, space: &str) -> Result<String, WenlanError> {
    if !is_library(root) {
        return Ok(folder_name(space));
    }
    let _one = changing();
    let given = read(root)?;
    // A team's Space keeps its pages in the team's folder and is noted so.
    if let Some(folder) = given.spaces.get(space) {
        return match folder.contains('/') {
            true => free_folder(root, &given, space),
            false => Ok(folder.clone()),
        };
    }
    let folder = free_folder(root, &given, space)?;
    let mut next = given.clone();
    next.spaces.insert(space.to_string(), folder.clone());
    write(root, &given, next)?;
    Ok(folder)
}

/// The Space `from` is called `to` now. Its folder gets the new name too,
/// unless only capitals changed. `from` stays in the list until [`forget`],
/// so what is still in the old folder is found.
pub fn rename(root: &Path, from: &str, to: &str) -> Result<(), WenlanError> {
    if !is_library(root) {
        return Ok(());
    }
    let _one = changing();
    let given = read(root)?;
    let mut next = given.clone();
    let folder = match given.own(from) {
        Some(old) if key(&folder_name(from)) == key(&folder_name(to)) => old.clone(),
        _ => free_folder(root, &given, to)?,
    };
    next.spaces.insert(to.to_string(), folder);
    write(root, &given, next)
}

/// Takes the old name of a renamed Space off the list.
pub fn forget(root: &Path, space: &str) -> Result<(), WenlanError> {
    if !is_library(root) {
        return Ok(());
    }
    let _one = changing();
    let given = read(root)?;
    let mut next = given.clone();
    next.spaces.remove(space);
    write(root, &given, next)
}

/// Writes down where `layout` puts each Space and team. A Space that is gone
/// keeps its folder while that is still there, so that no new Space takes
/// over what was left in it.
pub(crate) fn note(
    library: &Path,
    layout: &BTreeMap<String, String>,
    teams: &BTreeMap<String, Option<String>>,
) -> Result<(), WenlanError> {
    let _one = changing();
    let given = read(library)?;
    let mut next = given.clone();
    let there = |folder: &str| library.join("spaces").join(folder).is_dir();
    next.spaces.retain(|space, folder| {
        layout.contains_key(space) || there(folder.split('/').next().unwrap_or_default())
    });
    for (space, folder) in layout {
        // Given out while this pass was looking: that one counts.
        if folder.contains('/') || next.own(space).is_none() {
            next.spaces.insert(space.clone(), folder.clone());
        }
        if let (Some(Some(team)), Some((of_team, _))) = (teams.get(space), folder.split_once('/')) {
            next.teams.insert(key(team), of_team.to_string());
        }
    }
    write(library, &given, next)
}

#[cfg(test)]
#[path = "space_names_test.rs"]
mod tests;
