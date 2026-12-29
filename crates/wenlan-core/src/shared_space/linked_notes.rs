// SPDX-License-Identifier: Apache-2.0
//! Notes of an Obsidian vault that is linked on more than one of the person's
//! computers.
//!
//! The vault brings such a note to each computer by itself (Git, a cloud
//! drive), and each makes its own page of it, with its own id. The library
//! goes by page id, so without this it would bring the other computer's page
//! as well, as a second page named "Title (computer)".
//!
//! Each computer lists its vault notes in the library folder, in a file only
//! it writes: `vault-notes/<device>.json`, page id to path. A listed page
//! whose note is here too, at the same path and with a text both have had, is
//! this computer's own note: it is not taken from the library. The computer
//! that comes second does not share its page either, so a computer without
//! the vault gets the note once (twice when both shared it before either saw
//! the other's).
//!
//! A page with a note's title and text from a computer that has written no
//! list waits, so an older Wenlan with the same vault keeps its page to
//! itself until it is updated. Two different vaults of one name that hold the
//! same text at the same path count as one.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::version::{self, FolderRead};
use super::{skipped_write, Held, Pass, HISTORY_SCAN};
use crate::db::{MemoryDB, RestorePageError};
use crate::error::WenlanError;
use crate::linked_vault::LinkedVault;
use crate::pages::Page;
use crate::read_scope::ReadScope;

const DIR: &str = "vault-notes";
/// `app_metadata` key of [`Known`].
const KNOWN_KEY: &str = "library.vault_notes";

/// Page id to the note's path in the pages folder, `<vault folder>/<path>`.
type Notes = BTreeMap<String, String>;

/// Another computer's page of a note that is here as well.
#[derive(Debug, PartialEq, Eq, Clone, Serialize, Deserialize)]
struct Same {
    /// This computer's page of it.
    own: String,
    /// Where that page's note is, or was last.
    note: String,
    /// The other computer.
    device: String,
}

/// What earlier passes found, so a list that has not arrived yet changes
/// nothing.
#[derive(Debug, Default, PartialEq, Eq, Clone, Serialize, Deserialize)]
struct Known {
    #[serde(default)]
    same: BTreeMap<String, Same>,
    /// Pages of `same` that came before the vault was linked here and were
    /// archived here. That is never shared: the others still use the page.
    #[serde(default)]
    put_away: BTreeSet<String>,
}

fn vaults() -> Vec<LinkedVault> {
    #[cfg(test)]
    if let Some(folder) = tests::VAULT_FOLDER.with(|folder| *folder.borrow()) {
        return vec![LinkedVault {
            path: folder.into(),
            folder: folder.into(),
            ai_edits: None,
            linked_at: None,
            github: None,
        }];
    }
    crate::config::load_config().linked_vaults
}

/// The top folder of `note`.
fn vault_of(note: &str) -> &str {
    note.split_once('/').map_or("", |(folder, _)| folder)
}

/// Also written with no notes: that says there are none, and a list that is
/// not there says nothing.
fn write_list(folder: &Path, device: &str, notes: &Notes) -> Result<(), WenlanError> {
    use std::io::Write;
    let dir = folder.join(DIR);
    let path = dir.join(format!("{device}.json"));
    let text = serde_json::to_vec_pretty(notes)?;
    if std::fs::read(&path).is_ok_and(|listed| listed == text) {
        return Ok(());
    }
    std::fs::create_dir_all(&dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
    tmp.write_all(&text)?;
    tmp.flush()?;
    tmp.persist(&path)
        .map_err(|error| WenlanError::Io(error.error))?;
    Ok(())
}

/// What each other computer lists, by its id. One that cannot be read yet is
/// left out.
fn lists_of_others(folder: &Path, device: &str) -> HashMap<String, Notes> {
    let Ok(entries) = std::fs::read_dir(folder.join(DIR)) else {
        return HashMap::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let other = name.strip_suffix(".json")?;
            if other == device || !version::is_safe_id(other) {
                return None;
            }
            let bytes = std::fs::read(entry.path()).ok()?;
            Some((other.to_string(), serde_json::from_slice(&bytes).ok()?))
        })
        .collect()
}

impl Pass<'_> {
    /// The pages of this computer's own vault notes, by id.
    fn vault_notes_here(&self) -> Notes {
        let linked: HashSet<String> = vaults().into_iter().map(|link| link.folder).collect();
        let Some(root) = self.knowledge_path.filter(|_| !linked.is_empty()) else {
            return Notes::new();
        };
        crate::export::knowledge::KnowledgeWriter::new(root.into(), self.db)
            .page_files()
            .into_iter()
            .filter(|(_, file)| linked.contains(vault_of(file)))
            .collect()
    }

    /// Takes the notes this computer has from its own vault out of what the
    /// pass goes through: the other computers' pages of them, and this
    /// computer's own page where another already shares the note.
    pub(super) async fn leave_vault_notes(
        &self,
        local: &mut HashMap<String, Page>,
        read: &mut FolderRead,
        held: &BTreeMap<String, Held>,
    ) -> Result<(), WenlanError> {
        let device = self.settings.device_id.as_str();
        if !version::is_safe_id(device) {
            return Ok(());
        }
        let known: Known = match self.db.get_app_metadata(KNOWN_KEY).await? {
            Some(raw) => serde_json::from_str(&raw)?,
            None => Known::default(),
        };
        let mut now = known.clone();
        let active = |id: &str, local: &HashMap<String, Page>| {
            local.get(id).is_some_and(|page| page.status == "active")
        };
        let mut here = self.vault_notes_here();
        here.retain(|id, _| active(id, local));
        let linked: HashSet<String> = vaults().into_iter().map(|link| link.folder).collect();
        // A linked vault with no page: not read in yet, or the file that says
        // which page is which note cannot be read now. Nothing is concluded.
        let unclear = here.is_empty() && !linked.is_empty();
        if !self.settings.read_only && !unclear {
            write_list(&self.folder, device, &here)?;
        }
        let lists = lists_of_others(&self.folder, device);

        // The same notes, found before.
        let mut parted: Vec<String> = Vec::new();
        for (id, same) in &mut now.same {
            if let Some(note) = here.get(&same.own) {
                same.note.clone_from(note);
            }
            // The other computer left the vault, and its page goes on by
            // itself.
            let left = lists
                .get(&same.device)
                .is_some_and(|list| !list.contains_key(id))
                && live(read, id);
            let gone = match local.get(&same.own).filter(|own| own.status == "active") {
                // Two pages once they differ.
                Some(own) => left && !live_text(read, id).contains(&digest(&own.content)),
                // Deleted here: the vault takes that to the other computer,
                // unless one of the two has left it.
                None => left || (!unclear && !linked.contains(vault_of(&same.note))),
            };
            if gone {
                parted.push(id.clone());
            }
        }
        for id in parted {
            if now.put_away.contains(&id) {
                if !local.contains_key(&id) {
                    // Deleted for good here. It stays left out, as that
                    // delete would otherwise reach the computer that still
                    // uses the page.
                    now.same.remove(&id);
                    continue;
                }
                if !self.take_out_again(&id, local, read).await? {
                    // Tried again next pass: known as put away until it is
                    // back, so its archive is never shared.
                    continue;
                }
            }
            now.same.remove(&id);
            now.put_away.remove(&id);
        }

        // Those found now.
        let page_of: HashMap<&str, &str> = here
            .iter()
            .map(|(id, note)| (note.as_str(), id.as_str()))
            .collect();
        for (other, list) in &lists {
            for (id, note) in list {
                let Some(own) = page_of.get(note.as_str()).and_then(|own| local.get(*own)) else {
                    continue;
                };
                if here.contains_key(id) {
                    continue;
                }
                // Read in again here under a new id: that one is the note.
                let found = match now.same.get(id) {
                    Some(same) => !active(&same.own, local),
                    None => self.had_text(own, texts(read, id)).await?,
                };
                if found {
                    let same = Same {
                        own: own.id.clone(),
                        note: note.clone(),
                        device: other.clone(),
                    };
                    now.same.insert(id.clone(), same);
                }
            }
        }

        // One the library brought before the vault was linked here is a
        // second page of the note: the vault's stays, once both say the same.
        // A lock the person set on it here goes over to that one.
        for (id, same) in &now.same {
            let Some(page) = local.get(id).filter(|page| page.status == "active") else {
                continue;
            };
            let (version, locked) = (page.version, locked_here(page, held.get(id), read, device));
            let same_text = here.contains_key(&same.own)
                && local
                    .get(&same.own)
                    .is_some_and(|own| own.content.trim() == page.content.trim());
            let untouched = held
                .get(id)
                .is_some_and(|held| held.version == Some(version));
            if same_text && untouched && !now.put_away.contains(id) {
                if locked && !local[&same.own].review_required {
                    self.db.set_page_review_required(&same.own, true).await?;
                    local.insert(same.own.clone(), self.reload(&same.own).await?);
                }
                // Remembered first: an archive that is not known to be this
                // one would be shared, and the others would lose the page.
                now.put_away.insert(id.clone());
                self.keep_known(&now).await?;
                if let Some(archived) = self.archive_here(id, version).await? {
                    log::info!(
                        "[shared_space] {id} is a vault note that is here already; archived"
                    );
                    local.insert(id.clone(), archived);
                }
            }
        }

        let mut out: HashSet<String> = now
            .same
            .keys()
            .filter(|id| !local.contains_key(*id))
            .chain(now.put_away.iter().filter(|id| !active(id, local)))
            .cloned()
            .collect();
        out.extend(
            now.same
                .iter()
                .filter(|(id, same)| {
                    // Deleted there: the vault brings that here too.
                    let vault = vault_of(&same.note);
                    let there = lists
                        .get(&same.device)
                        .is_some_and(|list| list.values().any(|note| vault_of(note) == vault));
                    (live(read, id) || there)
                        && !read.pages.contains_key(&same.own)
                        && !held.contains_key(&same.own)
                })
                .map(|(_, same)| same.own.clone()),
        );
        // A page with the title and text of a note here, from a computer
        // whose list has not arrived: it waits for the list.
        for (id, versions) in &read.pages {
            let Some(head) = version::head(versions).filter(|_| !local.contains_key(id)) else {
                continue;
            };
            let from = head.winner.meta.device.as_deref();
            if from.is_none_or(|from| from == device || lists.contains_key(from)) {
                continue;
            }
            let key = MemoryDB::page_title_key(&head.winner.page.title);
            for own in here.keys().filter_map(|own| local.get(own)) {
                if MemoryDB::page_title_key(&own.title) == key
                    && self.had_text(own, texts(read, id)).await?
                {
                    out.insert(id.clone());
                }
            }
        }
        local.retain(|id, _| !out.contains(id));
        read.pages.retain(|id, _| !out.contains(id));
        read.proposals.retain(|id, _| !out.contains(id));
        read.decisions.retain(|id, _| !out.contains(id));
        if now != known {
            self.keep_known(&now).await?;
        }
        Ok(())
    }

    /// Brings a page that was put away back. `false` when it cannot be now.
    async fn take_out_again(
        &self,
        id: &str,
        local: &mut HashMap<String, Page>,
        read: &FolderRead,
    ) -> Result<bool, WenlanError> {
        let Some(page) = local.get(id).filter(|page| page.status == "archived") else {
            return Ok(true);
        };
        let versions = read.pages.get(id).map_or(&[][..], Vec::as_slice);
        let Some(head) = version::head(versions) else {
            return Ok(false);
        };
        // The others have deleted it since.
        if head.winner.meta.archived {
            return Ok(true);
        }
        let title = self.free_title(id, &page.title, head.winner).await?;
        let retitle = (title != page.title).then_some(title.as_str());
        let restored = self
            .db
            .restore_page(id, retitle, page.version, &ReadScope::Global)
            .await;
        match restored {
            Ok(_) => {
                let back = self.reload(id).await?;
                local.insert(id.to_string(), back);
                Ok(true)
            }
            Err(RestorePageError::Refused { code, .. }) => {
                log::warn!("[shared_space] {id} not restored this pass: {code:?}");
                Ok(false)
            }
            Err(RestorePageError::Failed(error)) => skipped_write(id, error),
        }
    }

    async fn keep_known(&self, known: &Known) -> Result<(), WenlanError> {
        self.db
            .set_app_metadata(KNOWN_KEY, &serde_json::to_string(known)?)
            .await
    }

    /// Whether `page` says or has said one of `texts` ([`digest`]s). Two
    /// vaults of one name can hold different notes at a path.
    async fn had_text(&self, page: &Page, texts: HashSet<String>) -> Result<bool, WenlanError> {
        if texts.is_empty() {
            return Ok(false);
        }
        let history = self.db.list_page_history(&page.id, HISTORY_SCAN).await?;
        Ok(std::iter::once(&page.content)
            .chain(history.iter().map(|entry| &entry.content))
            .any(|text| texts.contains(&digest(text))))
    }
}

fn digest(text: &str) -> String {
    version::body_digest(text.trim())
}

/// What the library's page `id` has said, in any version.
fn texts(read: &FolderRead, id: &str) -> HashSet<String> {
    read.pages
        .get(id)
        .into_iter()
        .flatten()
        .filter(|version| !version.page.body.trim().is_empty())
        .map(|version| digest(&version.page.body))
        .collect()
}

/// Whether the page was locked on this computer. A lock it had from the start
/// is only the other vault's, whose notes wait for the person's yes to AI
/// changes.
fn locked_here(page: &Page, held: Option<&Held>, read: &FolderRead, device: &str) -> bool {
    let versions = read.pages.get(&page.id).map_or(&[][..], Vec::as_slice);
    // As this computer last took or shared it: a later version, not taken yet,
    // may lift the lock.
    let last = held.and_then(|held| versions.iter().find(|version| version.sha == held.sha));
    page.review_required
        && last.is_some_and(|last| {
            !last.meta.locked
                || super::lock_change(versions, last)
                    .is_some_and(|change| change.meta.device.as_deref() == Some(device))
        })
}

/// Whether the library has the page, and not archived.
fn live(read: &FolderRead, id: &str) -> bool {
    version::head(read.pages.get(id).map_or(&[][..], Vec::as_slice))
        .is_some_and(|head| !head.winner.meta.archived)
}

/// What it says now.
fn live_text(read: &FolderRead, id: &str) -> HashSet<String> {
    read.pages
        .get(id)
        .and_then(|versions| version::head(versions))
        .map(|head| digest(&head.winner.page.body))
        .into_iter()
        .collect()
}

#[cfg(test)]
#[path = "linked_notes_test.rs"]
pub(super) mod tests;
