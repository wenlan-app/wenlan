// SPDX-License-Identifier: Apache-2.0
//! The main computer's allowlist of library versions for a future online reader.

use std::collections::{BTreeMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use serde::{Deserialize, Serialize};

use super::{library, named_space, read_settings, read_space_file, version, ShareSettings};
use crate::db::MemoryDB;
use crate::error::WenlanError;

const FILE: &str = "wenlan-online.json";
const TEMP: &str = ".wenlan-online.json.tmp";
static WARNED: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Default::default);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    id: String,
    version: String,
    space: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct Index {
    wenlan_online: u64,
    made_at: i64,
    main: String,
    pages: Vec<Entry>,
    /// Pages returned in step but rejected locally, plus held-back pages returned
    /// by the pass. Pages skipped for other reasons count in neither number.
    left_out: usize,
}

#[cfg(any(test, feature = "scratch-config"))]
pub fn set_online_reading_for_test(path: &Path, enabled: bool) -> Result<(), WenlanError> {
    super::change_settings(path, |store| {
        let changed = store.online_reading != enabled;
        store.online_reading = enabled;
        (changed, ())
    })
}

fn warn_once(path: &Path) {
    if WARNED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(path.to_owned())
    {
        log::warn!(
            "[shared_space] online index left foreign file {}",
            path.display()
        );
    }
}

// A missing file is writable. A present file belongs to us only by its mark.
fn ours(path: &Path) -> Result<bool, WenlanError> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(true),
        Err(e) => return Err(e.into()),
    };
    let marked = serde_json::from_slice::<serde_json::Value>(&bytes)
        .ok()
        .and_then(|value| value.get("wenlan_online").and_then(|v| v.as_u64()))
        == Some(1);
    if !marked {
        warn_once(path);
    }
    Ok(marked)
}

fn current(
    path: &Path,
    expected: &ShareSettings,
    enabled: bool,
) -> Result<Option<PathBuf>, WenlanError> {
    let store = read_settings(path)?;
    let Some(settings) = store.library else {
        return Ok(None);
    };
    if store.online_reading != enabled
        || settings.hosted
        || settings.host.is_some()
        || settings.folder != expected.folder
        || settings.device_id != expected.device_id
        || settings.device_id.is_empty()
    {
        return Ok(None);
    }
    let folder = library::engine_folder(Path::new(&settings.folder));
    let Some(file) = read_space_file(&folder)? else {
        return Ok(None);
    };
    if file.main_device.is_empty() || file.main_device != settings.device_id {
        return Ok(None);
    }
    Ok(Some(folder))
}

pub(super) async fn remove_if_off(path: &Path, settings: &ShareSettings) {
    let path = path.to_owned();
    let settings = settings.clone();
    let result = tokio::task::spawn_blocking(move || -> Result<(), WenlanError> {
        let Some(folder) = current(&path, &settings, false)? else {
            return Ok(());
        };
        remove_temp(&folder)?;
        let file = folder.join(FILE);
        if ours(&file)? {
            match std::fs::remove_file(file) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    })
    .await;
    if let Err(error) = result
        .map_err(|e| e.to_string())
        .and_then(|r| r.map_err(|e| e.to_string()))
    {
        log::warn!("[shared_space] online index removal: {error}");
    }
}

pub(super) async fn after_pass(
    db: &MemoryDB,
    path: &Path,
    settings: &ShareSettings,
    held: BTreeMap<String, (String, i64)>,
) {
    if let Err(error) = make_index(db, path, settings, held).await {
        log::warn!("[shared_space] online index not written: {error}");
    }
}

async fn make_index(
    db: &MemoryDB,
    path: &Path,
    settings: &ShareSettings,
    held: BTreeMap<String, (String, i64)>,
) -> Result<(), WenlanError> {
    let path_owned = path.to_owned();
    let expected = settings.clone();
    let folder = tokio::task::spawn_blocking(move || current(&path_owned, &expected, true))
        .await
        .map_err(|e| WenlanError::Generic(e.to_string()))??;
    let Some(folder) = folder else { return Ok(()) };
    let (entries, mut left_out) = select_pages(db, &folder, held).await?;
    write_selected(db, path, settings, folder, entries, &mut left_out).await
}

// Find just the requested version under each member, never read the folder again.
fn page_version(folder: &Path, id: &str, sha: &str) -> Option<version::PageVersion> {
    if !version::is_safe_id(id) || version::version_sha(&format!("{sha}.wlv")).is_none() {
        return None;
    }
    for (member, dir) in version::sub_dirs(&folder.join(version::MEMBERS_DIR)) {
        for ext in ["wlv", "md"] {
            let name = format!("{sha}.{ext}");
            let file = dir.join(version::PAGES_DIR).join(id).join(&name);
            let Ok(bytes) = std::fs::read(file) else {
                continue;
            };
            let Ok(found) = version::parse(&name, &bytes) else {
                continue;
            };
            if found.page.id.as_deref() == Some(id)
                && found.meta.author.member == member
                && version::file_kind(&found.meta) == version::PAGES_DIR
            {
                return Some(found);
            }
        }
    }
    None
}

async fn local_check(
    db: &MemoryDB,
    folder: &Path,
    id: &str,
    sha: &str,
    local_version: i64,
    cards: &HashSet<String>,
) -> Result<Option<Entry>, WenlanError> {
    let Some(page) = db.get_page(id).await? else {
        return Ok(None);
    };
    if page.status != "active"
        || page.review_required
        || matches!(page.creation_kind.as_str(), "source" | "imported")
        || crate::document_enrichment::is_source_page_id(id)
        || cards.contains(id)
        || page.version != local_version
    {
        return Ok(None);
    }
    let folder = folder.to_owned();
    let page_id = id.to_owned();
    let hash = sha.to_owned();
    let file = tokio::task::spawn_blocking(move || page_version(&folder, &page_id, &hash))
        .await
        .map_err(|e| WenlanError::Generic(e.to_string()))?;
    if file.is_none_or(|file| {
        named_space(file.space()) != named_space(page.space.as_deref())
            || file.state() != super::local_state(&page)
    }) {
        return Ok(None);
    }
    let space = match named_space(page.space.as_deref()) {
        Some(name) => match db.get_space(name).await? {
            Some(space) => space.id,
            None => return Ok(None),
        },
        None => String::new(),
    };
    Ok(Some(Entry {
        id: id.to_owned(),
        version: sha.to_owned(),
        space,
    }))
}

async fn select_pages(
    db: &MemoryDB,
    folder: &Path,
    held: BTreeMap<String, (String, i64)>,
) -> Result<(Vec<(Entry, i64)>, usize), WenlanError> {
    let cards: HashSet<String> = db
        .open_page_cards()
        .await?
        .into_iter()
        .map(|card| card.page_id)
        .collect();
    let mut entries = Vec::new();
    let mut left_out = 0;
    for (id, (sha, local_version)) in held {
        match local_check(db, folder, &id, &sha, local_version, &cards).await? {
            Some(entry) => entries.push((entry, local_version)),
            None => left_out += 1,
        }
    }
    Ok((entries, left_out))
}

async fn write_selected(
    db: &MemoryDB,
    path: &Path,
    settings: &ShareSettings,
    folder: PathBuf,
    entries: Vec<(Entry, i64)>,
    left_out: &mut usize,
) -> Result<(), WenlanError> {
    let path_owned = path.to_owned();
    let expected = settings.clone();
    let prepared_folder = folder.clone();
    let initial_pages = entries.iter().map(|(entry, _)| entry.clone()).collect();
    let count = *left_out;
    let prepared = tokio::task::spawn_blocking(move || {
        prepare_index(
            &path_owned,
            &expected,
            &prepared_folder,
            initial_pages,
            count,
        )
    })
    .await
    .map_err(|e| WenlanError::Generic(e.to_string()))??;
    if !prepared {
        return Ok(());
    }
    let pages = match recheck_pages(db, &folder, entries, left_out).await {
        Ok(pages) => pages,
        Err(error) => {
            let cleanup_folder = folder.clone();
            let _ = tokio::task::spawn_blocking(move || remove_temp(&cleanup_folder)).await;
            return Err(error);
        }
    };
    let path = path.to_owned();
    let expected = settings.clone();
    let count = *left_out;
    tokio::task::spawn_blocking(move || finish_index(&path, &expected, &folder, pages, count))
        .await
        .map_err(|e| WenlanError::Generic(e.to_string()))??;
    Ok(())
}

async fn recheck_pages(
    db: &MemoryDB,
    folder: &Path,
    entries: Vec<(Entry, i64)>,
    left_out: &mut usize,
) -> Result<Vec<Entry>, WenlanError> {
    let cards: HashSet<String> = db
        .open_page_cards()
        .await?
        .into_iter()
        .map(|card| card.page_id)
        .collect();
    let mut pages = Vec::new();
    for (entry, local_version) in entries {
        if let Some(now) =
            local_check(db, folder, &entry.id, &entry.version, local_version, &cards).await?
        {
            if now == entry {
                pages.push(entry);
                continue;
            }
        }
        *left_out += 1;
    }
    Ok(pages)
}

pub(super) async fn after_failed_pass(db: &MemoryDB, path: &Path, settings: &ShareSettings) {
    if let Err(error) = prune_index(db, path, settings).await {
        log::warn!("[shared_space] online index prune: {error}");
    }
}

async fn prune_index(
    db: &MemoryDB,
    path: &Path,
    settings: &ShareSettings,
) -> Result<(), WenlanError> {
    let path_owned = path.to_owned();
    let expected = settings.clone();
    let folder = tokio::task::spawn_blocking(move || current(&path_owned, &expected, true))
        .await
        .map_err(|e| WenlanError::Generic(e.to_string()))??;
    let Some(folder) = folder else { return Ok(()) };
    let index_folder = folder.clone();
    let index = tokio::task::spawn_blocking(move || -> Result<Option<Index>, WenlanError> {
        let file = index_folder.join(FILE);
        if !ours(&file)? {
            return Ok(None);
        }
        let bytes = match std::fs::read(file) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        Ok(Some(serde_json::from_slice(&bytes)?))
    })
    .await
    .map_err(|e| WenlanError::Generic(e.to_string()))??;
    let Some(index) = index else { return Ok(()) };
    let held = super::read_held(db, &super::Scope::Library.key()).await?;
    let mut candidates = BTreeMap::new();
    let mut original = BTreeMap::new();
    let mut left_out = index.left_out;
    for entry in index.pages {
        if let Some(last) = held.get(&entry.id).filter(|last| last.sha == entry.version) {
            if let Some(local_version) = last.version {
                candidates.insert(entry.id.clone(), (entry.version.clone(), local_version));
                original.insert(entry.id.clone(), entry);
                continue;
            }
        }
        left_out += 1;
    }
    let (entries, removed) = select_pages(db, &folder, candidates).await?;
    left_out += removed;
    let entries = entries
        .into_iter()
        .filter(|(entry, _)| {
            let unchanged = original.get(&entry.id) == Some(entry);
            if !unchanged {
                left_out += 1;
            }
            unchanged
        })
        .collect();
    write_selected(db, path, settings, folder, entries, &mut left_out).await
}

fn remove_temp(folder: &Path) -> Result<(), WenlanError> {
    match std::fs::remove_file(folder.join(TEMP)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

fn write_temp(folder: &Path, index: &Index) -> Result<(), WenlanError> {
    let bytes = serde_json::to_vec(index)?;
    remove_temp(folder)?;
    let mut output = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(folder.join(TEMP))?;
    let result = (|| -> Result<(), WenlanError> {
        output.write_all(&bytes)?;
        output.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = remove_temp(folder);
    }
    result
}

fn prepare_index(
    path: &Path,
    expected: &ShareSettings,
    folder: &Path,
    pages: Vec<Entry>,
    left_out: usize,
) -> Result<bool, WenlanError> {
    if current(path, expected, true)?.as_deref() != Some(folder) {
        return Ok(false);
    }
    let file = folder.join(FILE);
    if !ours(&file)? {
        return Ok(false);
    }
    if let Ok(bytes) = std::fs::read(&file) {
        if let Ok(existing) = serde_json::from_slice::<Index>(&bytes) {
            if existing.pages == pages && existing.left_out == left_out {
                return Ok(false);
            }
        }
    }
    let index = Index {
        wenlan_online: 1,
        made_at: chrono::Utc::now().timestamp(),
        main: expected.device_id.clone(),
        pages,
        left_out,
    };
    write_temp(folder, &index)?;
    Ok(true)
}

fn finish_index(
    path: &Path,
    expected: &ShareSettings,
    folder: &Path,
    pages: Vec<Entry>,
    left_out: usize,
) -> Result<(), WenlanError> {
    let file = folder.join(FILE);
    let temp = folder.join(TEMP);
    let result = (|| -> Result<bool, WenlanError> {
        if current(path, expected, true)?.as_deref() != Some(folder) || !ours(&file)? {
            return Ok(false);
        }
        if let Ok(bytes) = std::fs::read(&file) {
            if let Ok(existing) = serde_json::from_slice::<Index>(&bytes) {
                if existing.pages == pages && existing.left_out == left_out {
                    return Ok(false);
                }
            }
        }
        let mut index: Index = serde_json::from_slice(&std::fs::read(&temp)?)?;
        if index.pages != pages || index.left_out != left_out {
            index.pages = pages;
            index.left_out = left_out;
            write_temp(folder, &index)?;
        }
        if current(path, expected, true)?.as_deref() != Some(folder) || !ours(&file)? {
            return Ok(false);
        }
        std::fs::rename(&temp, file)?;
        Ok(true)
    })();
    match result {
        Ok(true) => Ok(()),
        Ok(false) => remove_temp(folder),
        Err(error) => {
            let _ = remove_temp(folder);
            Err(error)
        }
    }
}

#[cfg(test)]
#[path = "online_index_test.rs"]
mod tests;
