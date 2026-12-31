// SPDX-License-Identifier: Apache-2.0
//! A self-contained online reading snapshot of the library sync pass.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::Serialize;

use super::{
    library, memories, named_space, online_reading_at, read_space_file, version, ShareSettings,
};
use crate::db::MemoryDB;

const DIRECTORY: &str = "wenlan-online";
const TEMP_PREFIX: &str = "wenlan-online.new-";
const PART_LIMIT: usize = 1_000_000;

/// The exact versions accepted by this pass, not a second eligibility rule.
#[derive(Default)]
pub(super) struct PassSet {
    pub pages: BTreeMap<String, (String, i64)>,
    pub memories: BTreeMap<String, String>,
    pub held_back: u64,
}

#[derive(Serialize)]
struct Entry {
    id: String,
    space_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    kind: Option<String>,
    text: String,
    updated_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<i64>,
}

#[derive(Serialize)]
struct Part {
    name: String,
    bytes: usize,
    sha256: String,
}

#[derive(Serialize)]
struct Snapshot {
    format: u8,
    snapshot_id: String,
    made_at: String,
    held_back: u64,
    left_out: u64,
    parts: Vec<Part>,
    scopes: BTreeMap<String, Vec<String>>,
}

enum CopyItem<'a> {
    Page(&'a version::PageVersion, i64),
    Memory(&'a memories::MemVersion),
}

/// The single conversion point to replace when MCP-shaped entries are added.
fn entry_for(id: &str, space_id: Option<String>, item: CopyItem<'_>) -> Entry {
    match item {
        CopyItem::Page(page, number) => Entry {
            id: id.to_owned(),
            space_id,
            title: Some(page.page.title.clone()),
            kind: None,
            text: page.page.body.clone(),
            updated_at: page
                .page
                .modified
                .clone()
                .unwrap_or_else(|| page.meta.ts.clone()),
            version: Some(number),
        },
        CopyItem::Memory(memory) => Entry {
            id: id.to_owned(),
            space_id,
            title: None,
            kind: memory.file.kind.clone(),
            text: memory.file.text.clone(),
            updated_at: memory.meta.ts.clone(),
            version: None,
        },
    }
}

pub(super) async fn after_pass(
    db: &MemoryDB,
    settings_path: &Path,
    settings: &ShareSettings,
    selected: PassSet,
) -> Result<(), String> {
    let root = PathBuf::from(&settings.folder);
    let engine = library::engine_folder(&root);
    let file = read_space_file(&engine)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "library computer information is missing".to_string())?;
    if !library::is_main(&file, settings) {
        return Ok(());
    }
    let enabled = online_reading_at(settings_path).map_err(|e| e.to_string())?;
    if !enabled {
        if settings.read_only {
            return Err("could not remove wenlan-online from a copy that cannot be written".into());
        }
        return (|| {
            ensure_writable(&root)?;
            clean_leftovers(&root)?;
            remove_path(&root.join(DIRECTORY))
        })()
        .map_err(|e| {
            if e.kind() == io::ErrorKind::PermissionDenied {
                format!("could not remove wenlan-online from a copy that cannot be written: {e}")
            } else {
                format!("could not remove wenlan-online: {e}")
            }
        });
    }
    if settings.read_only {
        return Err(
            "the library copy is read-only; make it writable to update the online snapshot".into(),
        );
    }
    clean_leftovers(&root).map_err(|e| format!("cannot clean online snapshot leftovers: {e}"))?;
    let pages = version::read_folder(&engine);
    let memories = memories::read_folder(&engine);
    if pages.skipped > 0 || memories.skipped > 0 {
        return Err(
            "the library copy contains unreadable versions; snapshot left unchanged".into(),
        );
    }
    let mut entries = Vec::new();
    let mut held_back = selected.held_back;
    let mut left_out = 0;
    for (id, (sha, number)) in &selected.pages {
        let page = pages
            .pages
            .get(id)
            .and_then(|versions| versions.iter().find(|v| &v.sha == sha))
            .ok_or_else(|| format!("page {id} is missing from the library copy"))?;
        let local = db.get_page(id).await.map_err(|e| e.to_string())?;
        if crate::document_enrichment::is_source_page_id(id)
            || local
                .as_ref()
                .is_some_and(|p| matches!(p.creation_kind.as_str(), "source" | "imported"))
        {
            left_out += 1;
            continue;
        }
        if local.as_ref().is_none_or(|p| {
            p.version != *number || named_space(p.space.as_deref()) != named_space(page.space())
        }) {
            held_back += 1;
            continue;
        }
        let space_id = space_id(db, page.space()).await?;
        entries.push(entry_for(id, space_id, CopyItem::Page(page, *number)));
    }
    for (id, sha) in &selected.memories {
        let memory = memories
            .memories
            .get(id)
            .and_then(|versions| versions.iter().find(|v| &v.sha == sha))
            .ok_or_else(|| format!("memory {id} is missing from the library copy"))?;
        if memory.meta.deleted {
            continue;
        }
        let space_id = space_id(db, memory.file.space.as_deref()).await?;
        entries.push(entry_for(id, space_id, CopyItem::Memory(memory)));
    }
    write_snapshot(&root, &entries, held_back, left_out)
        .map_err(|e| format!("cannot write online snapshot: {e}"))
}

async fn space_id(db: &MemoryDB, name: Option<&str>) -> Result<Option<String>, String> {
    match named_space(name) {
        None => Ok(None),
        Some(name) => super::local_space_id(db, name)
            .await
            .map_err(|e| e.to_string())?
            .map(Some)
            .ok_or_else(|| format!("Space {name} is missing; snapshot left unchanged")),
    }
}

fn remove_path(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

fn clean_leftovers(root: &Path) -> io::Result<()> {
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if entry.file_name().to_string_lossy().starts_with(TEMP_PREFIX) {
            remove_path(&entry.path())?;
        }
    }
    Ok(())
}

fn sync_directory(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        File::open(path)?.sync_all()?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

fn write_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

fn ensure_writable(root: &Path) -> io::Result<()> {
    // Refuse mode-bit read-only folders even when the process is privileged.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if fs::metadata(root)?.permissions().mode() & 0o222 == 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "library copy is read-only",
            ));
        }
    }
    #[cfg(not(unix))]
    let _ = root;
    Ok(())
}

fn write_snapshot(root: &Path, entries: &[Entry], held_back: u64, left_out: u64) -> io::Result<()> {
    ensure_writable(root)?;
    let temp = root.join(format!("{TEMP_PREFIX}{}", uuid::Uuid::new_v4()));
    fs::create_dir(&temp)?;
    let result = (|| {
        let mut scopes: BTreeMap<String, Vec<String>> = BTreeMap::new();
        scopes.insert("library".into(), Vec::new());
        for entry in entries {
            scopes.get_mut("library").unwrap().push(entry.id.clone());
            if let Some(space) = &entry.space_id {
                scopes
                    .entry(space.clone())
                    .or_default()
                    .push(entry.id.clone());
            }
        }
        let mut parts = Vec::new();
        let mut batch: Vec<&Entry> = Vec::new();
        let mut size = 2;
        for entry in entries {
            let entry_size = serde_json::to_vec(entry).map_err(io::Error::other)?.len() + 1;
            if entry_size + 2 > PART_LIMIT {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "one entry exceeds the snapshot part size limit",
                ));
            }
            if !batch.is_empty() && size + entry_size > PART_LIMIT {
                write_part(&temp, &batch, &mut parts)?;
                batch.clear();
                size = 2;
            }
            batch.push(entry);
            size += entry_size;
        }
        if !batch.is_empty() {
            write_part(&temp, &batch, &mut parts)?;
        }
        let snapshot = Snapshot {
            format: 1,
            snapshot_id: uuid::Uuid::new_v4().to_string(),
            made_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            held_back,
            left_out,
            parts,
            scopes,
        };
        write_file(
            &temp.join("snapshot.json"),
            &serde_json::to_vec(&snapshot).map_err(io::Error::other)?,
        )?;
        sync_directory(&temp)?;
        let dest = root.join(DIRECTORY);
        publish(&temp, &dest)?;
        sync_directory(root)?;
        Ok(())
    })();
    // After an atomic exchange this is the old snapshot; on failure it is the unfinished one.
    let cleanup = remove_path(&temp);
    result.and(cleanup)
}

fn write_part(temp: &Path, entries: &[&Entry], parts: &mut Vec<Part>) -> io::Result<()> {
    let bytes = serde_json::to_vec(entries).map_err(io::Error::other)?;
    let name = format!("part-{:05}.json", parts.len() + 1);
    write_file(&temp.join(&name), &bytes)?;
    parts.push(Part {
        name,
        bytes: bytes.len(),
        sha256: version::sha256_hex(&bytes),
    });
    Ok(())
}

fn publish(temp: &Path, dest: &Path) -> io::Result<()> {
    match fs::symlink_metadata(dest) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return fs::rename(temp, dest),
        Err(error) => return Err(error),
        Ok(meta) if !meta.file_type().is_dir() => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "snapshot path is not a directory",
            ));
        }
        Ok(_) => {}
    }
    #[cfg(any(target_os = "linux", target_os = "android", target_os = "macos"))]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let from = CString::new(temp.as_os_str().as_bytes()).map_err(io::Error::other)?;
        let to = CString::new(dest.as_os_str().as_bytes()).map_err(io::Error::other)?;
        // Both pointers remain valid, NUL-terminated paths for the duration of the call.
        #[cfg(any(target_os = "linux", target_os = "android"))]
        let rc = unsafe {
            libc::renameat2(
                libc::AT_FDCWD,
                from.as_ptr(),
                libc::AT_FDCWD,
                to.as_ptr(),
                libc::RENAME_EXCHANGE,
            )
        };
        #[cfg(target_os = "macos")]
        let rc = unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), 0x00000002) }; // RENAME_SWAP
        if rc == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
    #[cfg(windows)]
    {
        // A crash between removal and rename leaves no snapshot; readers treat it as absent.
        remove_path(dest)?;
        fs::rename(temp, dest)
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        windows
    )))]
    {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "atomic snapshot replacement is unavailable",
        ))
    }
}

#[cfg(test)]
#[path = "online_snapshot_test.rs"]
mod tests;
