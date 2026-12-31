// SPDX-License-Identifier: Apache-2.0
//! The pictures and videos the library's pages show, the same on each of the
//! person's own computers through the library folder.
//!
//! ```text
//! <engine>/pictures/<sha256>.<extension>
//! ```
//!
//! Only files Wenlan stored travel ([`crate::attachments`]): their name ends
//! with the start of their hash, so what a page shows is the same file
//! everywhere. None is ever written over or removed, here or in the folder.
//! Large ones, and any past [`ROOM`], stay on their own computer: they would
//! hold up the pages on a slow line, and the library says so.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};

use wenlan_types::shared_space::NotSyncedWhy::{NoRoom, NotFromWenlan, TooLarge};
use wenlan_types::shared_space::{NotSynced, NotSyncedKind};

use super::version::{long_path_folder, sha256_hex};
use crate::attachments::{is_media, kind_for_name, ATTACHMENTS_DIR, HASH_PREFIX_CHARS};

pub(crate) const PICTURES_DIR: &str = "pictures";
const LARGEST: u64 = 20 * 1024 * 1024;
/// What all pictures in the folder may take. All of it can go to GitHub in
/// one push, which has half an hour.
const ROOM: u64 = 200 * 1024 * 1024;

/// Gives the folder the pictures called `names` that it lacks, and takes the
/// ones that are missing here. Answers with those of `shown` that stay here.
pub(super) fn exchange(
    folder: &Path,
    pages_root: &Path,
    names: &BTreeSet<String>,
    shown: &BTreeSet<String>,
) -> Vec<NotSynced> {
    let mut stay = Vec::new();
    if !names.iter().any(|name| kind_for_name(name).is_some()) {
        return stay;
    }
    let pictures = folder.join(PICTURES_DIR);
    let mut there = in_folder(&pictures);
    let mut room = ROOM.saturating_sub(there.values().map(|copy| copy.bytes).sum());
    let here = pages_root.join(ATTACHMENTS_DIR);
    for name in names.iter().filter(|name| kind_for_name(name).is_some()) {
        let file = here.join(name);
        let mut stays = |called: &str, why| {
            if shown.contains(name) {
                stay.push(NotSynced {
                    kind: NotSyncedKind::Picture,
                    name: called.to_owned(),
                    why,
                });
            }
        };
        let Some(hash) = hash_in(name) else {
            if file.is_file() {
                stays(name, NotFromWenlan);
            }
            continue;
        };
        let kept = there.get(hash);
        let moved = match (std::fs::symlink_metadata(&file), kept) {
            // Drawn on here since: it stays as the person left it, and only here.
            (Ok(found), Some(copy)) if found.is_file() && found.len() != copy.bytes => {
                stays(&as_the_person_named(name, hash), NotFromWenlan);
                continue;
            }
            (Ok(_), Some(_)) => continue,
            (Ok(found), None) if !found.is_file() => continue,
            (Ok(found), None) if found.len() > LARGEST.min(room) => {
                let large = found.len() > LARGEST;
                let why = if large { TooLarge } else { NoRoom };
                stays(&as_the_person_named(name, hash), why);
                continue;
            }
            (Ok(_), None) => give(&pictures, name, hash, &file).map(|given| match given {
                Some(copy) => {
                    room = room.saturating_sub(copy.bytes);
                    there.insert(hash.to_owned(), copy);
                }
                None => stays(&as_the_person_named(name, hash), NotFromWenlan),
            }),
            (Err(error), Some(copy)) if error.kind() == std::io::ErrorKind::NotFound => {
                take(&here, name, copy)
            }
            (Err(_), _) => continue,
        };
        // One picture that cannot be read does not stop the others.
        if let Err(error) = moved {
            log::warn!("[shared_space] the picture {name} is not synced this pass: {error}");
        }
    }
    stay
}

/// `boat-7c0c3033fd.png` as `boat.png`.
fn as_the_person_named(name: &str, hash: &str) -> String {
    name.replacen(&format!("-{hash}."), ".", 1)
}

struct Copy {
    path: PathBuf,
    bytes: u64,
}

/// The start of the hash in a name Wenlan gave: `<stem>-<hash>.<extension>`.
/// Every computer can have a file of such a name.
fn hash_in(name: &str) -> Option<&str> {
    kind_for_name(name)?;
    let (stem, hash) = name.rsplit_once('.')?.0.rsplit_once('-')?;
    let plain = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
    (!stem.is_empty() && stem.chars().all(plain) && is_hash(hash, HASH_PREFIX_CHARS))
        .then_some(hash)
}

fn is_hash(text: &str, long: usize) -> bool {
    text.len() == long && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The folder's pictures by the start of their hash.
fn in_folder(pictures: &Path) -> BTreeMap<String, Copy> {
    let entries = std::fs::read_dir(pictures).into_iter().flatten().flatten();
    entries
        .filter_map(|entry| {
            let path = entry.path();
            let sha = path.file_stem()?.to_str()?;
            // `DirEntry` does not follow a link.
            let about = entry.metadata().ok().filter(std::fs::Metadata::is_file)?;
            is_hash(sha, 64).then(|| {
                let start = sha[..HASH_PREFIX_CHARS].to_owned();
                (
                    start,
                    Copy {
                        bytes: about.len(),
                        path: path.clone(),
                    },
                )
            })
        })
        .collect()
}

/// Whether a file of the folder's pictures, by its name there, holds
/// something else than its name says.
pub(crate) fn is_damaged(name: &str, holds: &[u8]) -> bool {
    name.split_once('.')
        .is_some_and(|(sha, _)| is_hash(sha, 64) && sha != sha256_hex(holds))
}

/// `None` when it was changed since Wenlan stored it, or is not whole yet.
fn give(pictures: &Path, name: &str, hash: &str, file: &Path) -> std::io::Result<Option<Copy>> {
    let holds = std::fs::read(file)?;
    let sha = sha256_hex(&holds);
    if !sha.starts_with(hash) || !is_media(name, &holds) {
        return Ok(None);
    }
    let extension = name.rsplit('.').next().unwrap_or_default();
    let path = write(pictures, &format!("{sha}.{extension}"), &holds)?;
    let bytes = holds.len() as u64;
    Ok(Some(Copy { path, bytes }))
}

fn take(here: &Path, name: &str, copy: &Copy) -> std::io::Result<()> {
    if copy.bytes > LARGEST {
        return Ok(());
    }
    let holds = std::fs::read(&copy.path)?;
    let file = copy.path.file_name().unwrap_or_default().to_string_lossy();
    // One that is still arriving does not fit its name yet.
    if !is_damaged(&file, &holds) && is_media(name, &holds) {
        write(here, name, &holds)?;
    }
    Ok(())
}

/// Never over a file that is there.
fn write(dir: &Path, name: &str, holds: &[u8]) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let dir = long_path_folder(dir);
    let mut temp = tempfile::Builder::new()
        .prefix(".writing-")
        .tempfile_in(&dir)?;
    temp.write_all(holds)?;
    temp.as_file().sync_all()?;
    let path = dir.join(name);
    match temp.persist_noclobber(&path) {
        Err(error) if !path.exists() => Err(error.error),
        _ => Ok(path),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_name_wenlan_gave_travels() {
        assert_eq!(hash_in("the-boat-7c0c3033fd.png"), Some("7c0c3033fd"));
        assert_eq!(hash_in("船-7c0c3033fd.jpg"), Some("7c0c3033fd"));
        for name in [
            "boat.png",
            "aux.png",
            "-7c0c3033fd.png",
            "boat-7c0c3033fd.pdf",
            "boat-7C0C3033FD.png",
            "a:b-7c0c3033fd.png",
            "../boat-7c0c3033fd.png",
        ] {
            assert_eq!(hash_in(name), None, "{name}");
        }
    }

    #[test]
    fn a_picture_that_does_not_fit_stays_and_nothing_is_written_over() {
        let root = tempfile::tempdir().unwrap();
        let (folder, pages) = (root.path().join("engine"), root.path().join("pages"));
        let here = pages.join(ATTACHMENTS_DIR);
        std::fs::create_dir_all(&here).unwrap();
        let named = |holds: &[u8]| {
            let name = format!("boat-{}.png", &sha256_hex(holds)[..HASH_PREFIX_CHARS]);
            std::fs::write(here.join(&name), holds).unwrap();
            name
        };
        let png = |more: usize| [b"\x89PNG\r\n\x1a\n".as_slice(), &vec![0; more]].concat();
        let sent = named(&png(10));
        let large = named(&png(LARGEST as usize));
        let no_picture = named(b"only text");
        let changed = named(&png(20));
        std::fs::write(here.join(&changed), png(30)).unwrap();
        let names: BTreeSet<_> = [&sent, &large, &no_picture, &changed]
            .into_iter()
            .cloned()
            .collect();
        let stay = exchange(&folder, &pages, &names, &names);
        let why: Vec<_> = stay.iter().map(|one| one.why).collect();
        assert_eq!(why.len(), 3);
        assert!(why.contains(&TooLarge) && why.contains(&NotFromWenlan));
        assert!(stay.iter().all(|one| one.name == "boat.png"));
        let there = in_folder(&folder.join(PICTURES_DIR));
        assert_eq!(there.keys().collect::<Vec<_>>(), [hash_in(&sent).unwrap()]);

        // Drawn on here since: it stays as the person left it.
        std::fs::write(here.join(&sent), png(40)).unwrap();
        let stay = exchange(&folder, &pages, &names, &names);
        assert_eq!(std::fs::read(here.join(&sent)).unwrap(), png(40));
        assert_eq!(stay.len(), 4, "and it is said: {stay:?}");
    }
}
