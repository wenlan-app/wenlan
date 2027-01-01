// SPDX-License-Identifier: Apache-2.0
//! Two of one person's libraries that never met, before they are brought
//! together: the person is asked once, and sees how much each one holds.
//!
//! A library is known by the ids of its members: `space.json` names them, and
//! each one's files lie under its id. This Wenlan keeps the ids of the
//! libraries it belongs to or once did, and of those the person said yes to
//! ([`SettingsStore::met`]). Any other id in the folder is a stranger, and
//! with a stranger there nothing goes in or out: every way into the folder
//! asks [`strangers_in`], whatever the pages look like.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use wenlan_types::shared_space::{LibraryHolds, TwoLibraries};

use super::{change_settings, folder_for, own_shares, read_settings, read_space_file, version};
use super::{ensure_space_file_if, share_settings_at, SpaceFile, SpaceMember, LIBRARY_NAME};
use super::{memories, rules, skills, Scope, SettingsStore, ShareSettings};
use crate::db::MemoryDB;
use crate::error::WenlanError;

/// What a caller is told that did not ask the person.
pub const ASKS_FIRST: &str = "This place already holds another library, and this computer \
    has things of its own too. Nothing was sent. Stop syncing here if it is on, then set it up \
    again: Wenlan asks you once before it brings the two together.";

/// What a caller is told while a cloud drive brought a library's files and not
/// its list yet.
pub const STILL_ARRIVING: &str = "The library in this folder is still arriving. Nothing was \
    sent. Try again once your cloud drive has brought all of it.";

/// Between the ids in [`TwoLibraries::library`]. No id has one.
const AND: char = '+';

/// The computers a pass reads from: those there when it began, all known.
/// Files of any other that arrive meanwhile wait for the next pass, which
/// asks about them.
pub(super) type Members = BTreeSet<String>;

/// The ids in a folder.
struct There {
    /// Those `space.json` names as one library.
    named: BTreeSet<String>,
    /// Those with files. A cloud drive can bring these first, or beside a
    /// list that is this computer's own.
    with_files: BTreeSet<String>,
}

impl There {
    fn look(folder: &Path, file: Option<&SpaceFile>) -> Result<Self, WenlanError> {
        let members = version::listed_sub_dirs(&folder.join(version::MEMBERS_DIR))?;
        let named = file.into_iter().flat_map(|file| {
            let members = file.members.iter().map(|member| &member.id);
            members.chain(&file.brought_in).cloned()
        });
        Ok(Self {
            named: named.collect(),
            with_files: members.into_iter().map(|(id, _)| id).collect(),
        })
    }

    fn all(self) -> BTreeSet<String> {
        self.named.into_iter().chain(self.with_files).collect()
    }
}

/// Whether a library's files are in `folder`.
pub(super) fn has_files(folder: &Path) -> Result<bool, WenlanError> {
    Ok(!There::look(folder, None)?.with_files.is_empty())
}

impl SettingsStore {
    fn strangers(&self, there: &There) -> BTreeSet<String> {
        let mine = self.library.iter().map(|share| &share.member_id);
        let known: BTreeSet<&String> = mine.chain(self.met.iter().flatten()).collect();
        // The list is of one library: with one of them known, all are.
        let list_is_known = there.named.iter().any(|id| known.contains(id));
        let named = there.named.iter().filter(|_| !list_is_known);
        let files = there.with_files.iter();
        let files = files.filter(|id| !there.named.contains(*id) && !known.contains(id));
        named.chain(files).cloned().collect()
    }
}

/// The ids in `folder` of libraries this computer never belonged to and the
/// person said no yes to. `file` is its `space.json`.
pub(super) fn strangers_in(
    settings_path: &Path,
    folder: &Path,
    file: Option<&SpaceFile>,
) -> Result<BTreeSet<String>, WenlanError> {
    strangers_of(settings_path, &There::look(folder, file)?)
}

fn strangers_of(settings_path: &Path, there: &There) -> Result<BTreeSet<String>, WenlanError> {
    let store = read_settings(settings_path)?;
    let own = store.library.as_ref().map(|share| &share.member_id);
    if store.met.is_none() && own.is_some_and(|id| there.named.contains(id)) {
        // It synced here before Wenlan asked: what the list names came
        // together then. Files it does not name can be from another library.
        accept(settings_path, there.named.clone())?;
        return Ok(read_settings(settings_path)?.strangers(there));
    }
    Ok(store.strangers(there))
}

/// This computer begins the library in an empty `folder`: a list that names
/// it, and nothing else of the person's. Returns the id it is named by.
/// Nothing syncs there before [`super::join_as`] with that id, so no pass can
/// put a page beside the list while GitHub answers.
pub(crate) async fn begin_library(
    settings_path: &Path,
    chosen: &Path,
    member_name: &str,
) -> Result<String, WenlanError> {
    let own = share_settings_at(settings_path, &Scope::Library)?.map(|share| share.member_id);
    let id = own.unwrap_or_else(|| uuid::Uuid::new_v4().simple().to_string());
    // Known from now on, so a start that is cut off is no other library later.
    accept(settings_path, [id.clone()].into())?;
    let folder = folder_for(&Scope::Library, &chosen.to_string_lossy());
    let settings_path = settings_path.to_path_buf();
    let me = SpaceMember {
        id: id.clone(),
        name: member_name.to_owned(),
    };
    blocking(move || ensure_library_file(&settings_path, &folder, &me)).await?;
    Ok(id)
}

fn accept(settings_path: &Path, ids: BTreeSet<String>) -> Result<(), WenlanError> {
    change_settings(settings_path, |store| {
        store.met.get_or_insert_default().extend(ids);
        (true, ())
    })
}

/// Nothing may go in or out while a stranger is there.
fn no_strangers(settings_path: &Path, there: &There) -> Result<(), WenlanError> {
    if strangers_of(settings_path, there)?.is_empty() {
        return Ok(());
    }
    Err(WenlanError::Conflict(ASKS_FIRST.into()))
}

/// Looked at again once the files were read and before any is used: a cloud
/// drive can bring another library meanwhile.
pub(super) async fn still_no_strangers(
    settings_path: &Path,
    folder: &Path,
) -> Result<(), WenlanError> {
    let (settings_path, folder) = (settings_path.to_path_buf(), folder.to_path_buf());
    blocking(move || {
        let file = read_space_file(&folder)?;
        no_strangers(&settings_path, &There::look(&folder, file.as_ref())?)
    })
    .await
}

/// This computer's library, the folder it syncs in and whom to read there:
/// `None` when it has none, only reads it, the folder is not there, or a
/// stranger is.
pub(super) fn open_library(
    settings_path: &Path,
) -> Result<Option<(ShareSettings, PathBuf, Members)>, WenlanError> {
    let Some(settings) = share_settings_at(settings_path, &Scope::Library)? else {
        return Ok(None);
    };
    let folder = super::library::engine_folder(Path::new(&settings.folder));
    let Ok(Some(file)) = read_space_file(&folder) else {
        return Ok(None);
    };
    let there = There::look(&folder, Some(&file))?;
    let open = !settings.read_only && strangers_of(settings_path, &there)?.is_empty();
    let mut members = there.all();
    members.insert(settings.member_id.clone());
    Ok(open.then_some((settings, folder, members)))
}

/// [`super::ensure_space_file`] for the library. What came together before is
/// listed too, so the other computers ask nothing about it.
pub(super) fn ensure_library_file(
    settings_path: &Path,
    folder: &Path,
    me: &SpaceMember,
) -> Result<SpaceFile, WenlanError> {
    ensure_space_file_if(folder, &Scope::Library, LIBRARY_NAME, me, |file| {
        // One look for both: what arrives after it is asked about later.
        let there = There::look(folder, Some(file))?;
        no_strangers(settings_path, &there)?;
        let listed = |id: &String| file.members.iter().any(|member| member.id == *id);
        let files = there.with_files.into_iter();
        let more: Vec<String> = files.filter(|id| *id != me.id && !listed(id)).collect();
        file.brought_in.extend(more);
        Ok(())
    })
}

async fn there_at(
    settings_path: &Path,
    chosen: &Path,
) -> Result<(bool, BTreeSet<String>), WenlanError> {
    let folder = folder_for(&Scope::Library, &chosen.to_string_lossy());
    let settings_path = settings_path.to_path_buf();
    blocking(move || {
        let file = read_space_file(&folder)?;
        let there = There::look(&folder, file.as_ref())?;
        let strangers = strangers_of(&settings_path, &there)?;
        Ok((!there.all().is_empty(), strangers))
    })
    .await
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, WenlanError> + Send + 'static,
) -> Result<T, WenlanError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| WenlanError::Generic(format!("shared folder task: {error}")))?
}

/// Whether `chosen` holds a library this computer belongs to, or did. One
/// whose list cannot be read is not known.
pub async fn knows_library(settings_path: &Path, chosen: &Path) -> bool {
    let there = there_at(settings_path, chosen).await;
    there.is_ok_and(|(any, strangers)| any && strangers.is_empty())
}

/// The rules and skills of this computer, also while they do not travel yet:
/// they will once the person signs in, and nobody asks then.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RulesHere {
    /// What the person is shown.
    pub rules: usize,
    pub skills: usize,
    /// Whether there is any text or skill of the person's at all. A heading
    /// counts as no rule, and a skill with a picture stays here.
    pub any: bool,
}

/// Whether `chosen` holds anything of a library this computer never met.
/// Without that there is nothing to count or to ask.
pub async fn has_strangers(settings_path: &Path, chosen: &Path) -> Result<bool, WenlanError> {
    Ok(!there_at(settings_path, chosen).await?.1.is_empty())
}

/// The person said yes to [`TwoLibraries::library`]. Counts only for what
/// they were asked about, and only while it is in `chosen`.
pub async fn agree_to_library(
    settings_path: &Path,
    chosen: &Path,
    library: &str,
) -> Result<(), WenlanError> {
    let (_, mut strangers) = there_at(settings_path, chosen).await?;
    strangers.retain(|id| library.split(AND).any(|asked| asked == id));
    if strangers.is_empty() {
        return Ok(());
    }
    accept(settings_path, strangers)
}

/// The library in `chosen` and the one here, when they never were one and
/// both hold something. `None` when there is nothing to ask.
pub async fn two_libraries(
    db: &MemoryDB,
    settings_path: &Path,
    chosen: &Path,
    rules_here: RulesHere,
) -> Result<Option<TwoLibraries>, WenlanError> {
    Ok(compare(db, settings_path, chosen, rules_here).await?.1)
}

/// [`two_libraries`] at the moment this computer starts to sync in `chosen`
/// or already does: with nothing to ask, it belongs to that library from now
/// on.
pub async fn meet(
    db: &MemoryDB,
    settings_path: &Path,
    chosen: &Path,
    rules_here: RulesHere,
) -> Result<Option<TwoLibraries>, WenlanError> {
    let (strangers, question) = compare(db, settings_path, chosen, rules_here).await?;
    if question.is_none() && !strangers.is_empty() {
        accept(settings_path, strangers)?;
    }
    Ok(question)
}

async fn compare(
    db: &MemoryDB,
    settings_path: &Path,
    chosen: &Path,
    rules_here: RulesHere,
) -> Result<(BTreeSet<String>, Option<TwoLibraries>), WenlanError> {
    let (_, strangers) = there_at(settings_path, chosen).await?;
    if strangers.is_empty() {
        return Ok((strangers, None));
    }
    let folder = folder_for(&Scope::Library, &chosen.to_string_lossy());
    let whole = crate::github_folder::library::repository_of(chosen).is_some();
    let listed = folder.clone();
    if !whole && blocking(move || read_space_file(&listed)).await?.is_none() {
        return Err(WenlanError::Conflict(STILL_ARRIVING.into()));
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
    here.memories = memories::how_many_here(db, &own_spaces).await?;
    (here.rules, here.skills) = (rules_here.rules, rules_here.skills);
    // The numbers are for the person. Empty is a computer with nothing at all,
    // whatever travels.
    let (pages, memories) = db.export_content_heads().await?;
    here.something = pages > 0 || !memories.is_empty() || rules_here.any;
    if !here.something {
        return Ok((strangers, None));
    }
    let mut there = blocking(move || holds(&folder)).await?;
    there.something = there != LibraryHolds::default();
    if !there.something {
        // The list names a computer. Its pages can still come: the cloud drive
        // brings them later, or that computer has not sent them yet.
        there.arriving = true;
    }
    let library = Vec::from_iter(strangers.iter().cloned()).join(&AND.to_string());
    let question = TwoLibraries {
        library,
        here,
        there,
    };
    Ok((strangers, Some(question)))
}

fn holds(folder: &Path) -> Result<LibraryHolds, WenlanError> {
    let read = version::read_folder(folder);
    let mut holds = LibraryHolds {
        arriving: read.skipped > 0,
        memories: memories::how_many_in(folder),
        rules: rules::how_many_in(folder)?,
        skills: skills::how_many_in(folder)?,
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
    Ok(holds)
}
