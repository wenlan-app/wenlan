// SPDX-License-Identifier: Apache-2.0
//! Owns the on-disk personal manifest and its immutable, private file payloads.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Mutex,
};

use anyhow::{bail, ensure, Context, Result};
use hmac::Mac;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use wenlan_core::rulesync_personal::{reject_secret_lines, PERSONAL_TARGETS};
use wenlan_core::rulesync_settings::{personal::contains_key, settings_mac};

use super::{
    is_rule_or_skill, snapshot_has_credentials, AdoptedSkill, Delivery, Kind, Manifest, Pending,
    PersonalMaster, Setup, UnsupportedRulesyncState,
};
use crate::rulesync_apply::{ApplyOutcome, FileRoot, Snapshot};

pub(super) const MANIFEST: &str = "personal.json";
const BLOBS: &str = "personal-blobs";
const FORMAT: u32 = 3;

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub(super) struct BlobHash(String);

impl BlobHash {
    pub(super) fn of(bytes: &[u8]) -> Self {
        Self(hex::encode(Sha256::digest(bytes)))
    }

    fn path(&self) -> Result<PathBuf> {
        ensure!(
            self.0.len() == 64
                && self
                    .0
                    .bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f')),
            "invalid personal rules blob hash"
        );
        Ok(Path::new(BLOBS).join(&self.0))
    }
}

/// What every reader tells the person when the saved rules name a stored
/// file that is gone or no longer matches. Wenlan never repairs, deletes or
/// rewrites the store on its own; moving the folder aside keeps it whole.
pub(crate) const SAVED_RULES_UNREADABLE: &str = "Wenlan can't read your saved rules, so it is leaving them and your tools' files as they are. To start over, move the rulesync folder out of Wenlan's data folder, then run `wenlan rules adopt`.";

/// The refusal for saved rules that can't be read. Every route that loads
/// the store stops on it before writing anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SavedRulesUnreadable {
    /// The stored file the rules name; only compared, never shown.
    blob: String,
    damaged: bool,
}

impl SavedRulesUnreadable {
    fn new(hash: &BlobHash, damaged: bool) -> Self {
        Self {
            blob: hash.0.clone(),
            damaged,
        }
    }
}

impl std::fmt::Display for SavedRulesUnreadable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(SAVED_RULES_UNREADABLE)
    }
}

impl std::error::Error for SavedRulesUnreadable {}

pub(crate) fn saved_rules_unreadable(error: &anyhow::Error) -> bool {
    error.downcast_ref::<SavedRulesUnreadable>().is_some()
}

/// Remembers the last condition logged so a background loop says it once:
/// again only after it changes or clears.
#[derive(Debug)]
pub(crate) struct LogOnce<K>(Option<K>);

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum LogChange {
    Same,
    Started,
    Cleared,
}

impl<K: PartialEq> LogOnce<K> {
    pub(crate) const fn new() -> Self {
        Self(None)
    }

    pub(crate) fn observe(&mut self, now: Option<K>) -> LogChange {
        if self.0 == now {
            return LogChange::Same;
        }
        let change = if now.is_some() {
            LogChange::Started
        } else {
            LogChange::Cleared
        };
        self.0 = now;
        change
    }
}

static SAVED_RULES_LOG: std::sync::Mutex<LogOnce<SavedRulesUnreadable>> =
    std::sync::Mutex::new(LogOnce::new());

/// Logs saved rules that can't be read once, until that changes or a load
/// succeeds; callers leave this error out of their own per-round warnings.
/// `None` is a successful load. Other errors leave the record as it is.
pub(super) fn note_saved_rules(error: Option<&anyhow::Error>) {
    let now = match error {
        None => None,
        Some(error) => match error.downcast_ref::<SavedRulesUnreadable>() {
            Some(unreadable) => Some(unreadable.clone()),
            None => return,
        },
    };
    let damaged = now.as_ref().is_some_and(|unreadable| unreadable.damaged);
    let mut log = SAVED_RULES_LOG
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match log.observe(now) {
        LogChange::Same => (),
        LogChange::Started => tracing::warn!(
            damaged,
            "[rules setup] saved rules can't be read; nothing is synced or changed until the person starts over"
        ),
        LogChange::Cleared => tracing::info!("[rules setup] saved rules can be read again"),
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct StoredSetup {
    format: u32,
    pub(super) state: Manifest<BlobHash>,
}

impl Setup {
    pub(super) fn load_if_present(&self) -> Result<Option<Manifest>> {
        match std::fs::symlink_metadata(self.data.join(MANIFEST)) {
            Ok(_) => self.load(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error).context("check for a local setup backup"),
        }
    }

    /// The personal target ids the adopted setup delivers to now.
    pub(crate) fn enrolled_target_ids(&self) -> Result<BTreeSet<&'static str>> {
        Ok(self
            .load_if_present()?
            .map(|manifest| {
                PERSONAL_TARGETS
                    .iter()
                    .filter(|target| manifest.master.enrolls_target(target.id))
                    .map(|target| target.id)
                    .collect()
            })
            .unwrap_or_default())
    }

    /// Names of the skills in the adopted personal setup.
    pub(crate) fn adopted_skill_names(&self) -> Result<BTreeSet<String>> {
        Ok(self
            .load_if_present()?
            .map(|manifest| {
                manifest
                    .master
                    .skills
                    .iter()
                    .map(|skill| skill.name.clone())
                    .collect()
            })
            .unwrap_or_default())
    }

    pub(super) fn load(&self) -> Result<Option<Manifest>> {
        let root = self.data_files()?.with_private_directories();
        let Some(stored) = StoredSetup::read(&root)? else {
            return Ok(None);
        };
        let loaded = stored.load_contents(&root);
        // An unlocked status reader can race a successful restore, which
        // removes the manifest first and then retires its blob directory.
        match loaded {
            Ok(mut manifest) => {
                note_saved_rules(None);
                super::release_saved_kept_versions(&mut manifest, &self.home);
                Ok(Some(manifest))
            }
            Err(_) if root.read_private(Path::new(MANIFEST), None)? == Snapshot::Absent => Ok(None),
            Err(error) => {
                note_saved_rules(Some(&error));
                Err(error)
            }
        }
    }

    pub(super) fn save(&self, manifest: &Manifest) -> Result<()> {
        let root = self.data_files()?.with_private_directories();
        save_manifest(&root, manifest)
    }
}

type LoadedSetup = ((PathBuf, Vec<u8>), Manifest);
static LOADED_SETUP: Mutex<Option<LoadedSetup>> = Mutex::new(None);

impl StoredSetup {
    pub(super) fn read(root: &FileRoot) -> Result<Option<Self>> {
        let path = Path::new(MANIFEST);
        let bytes = match root.read_private(path, None)? {
            Snapshot::File { bytes, .. } => bytes,
            Snapshot::Absent => return Ok(None),
            _ => bail!("unexpected personal rules master file type"),
        };
        let mut stored: Self = serde_json::from_slice(&bytes).context(UnsupportedRulesyncState)?;
        ensure!(stored.format == FORMAT, UnsupportedRulesyncState);
        discard_legacy_source_receipts(&mut stored.state);
        Ok(Some(stored))
    }

    pub(super) fn load_contents(&self, root: &FileRoot) -> Result<Manifest> {
        let mut cache = BTreeMap::<String, Vec<u8>>::new();
        let mut manifest = map_contents(root, &self.state, None, |hash| {
            if let Some(bytes) = cache.get(&hash.0) {
                return Ok(bytes.clone());
            }
            let blob = hash.path()?;
            let Snapshot::File { bytes, .. } = root.read_private(&blob, None)? else {
                return Err(SavedRulesUnreadable::new(hash, false).into());
            };
            if BlobHash::of(&bytes).0 != hash.0 {
                return Err(SavedRulesUnreadable::new(hash, true).into());
            }
            cache.insert(hash.0.clone(), bytes.clone());
            Ok(bytes)
        })?;
        let key = serde_json::to_vec(&self.state)
            .ok()
            .map(|state| (root.path().to_path_buf(), state));
        if let Some(manifest) = key.as_ref().and_then(|key| {
            let cached = LOADED_SETUP
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            cached
                .as_ref()
                .filter(|(old, _)| old == key)
                .map(|(_, manifest)| manifest.clone())
        }) {
            return Ok(manifest);
        }
        filter_key_skills(&mut manifest, &cache)?;
        super::restore_rules::forget_leftover_shared(&mut manifest);
        check_saved_rules_and_skills(&manifest)?;
        if let Some(key) = key {
            *LOADED_SETUP
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((key, manifest.clone()));
        }
        Ok(manifest)
    }
}

// Retire journaled source writes using the recorded operation kind. Tool
// files still use the ordinary recovery journal.
fn discard_legacy_source_receipts<T>(manifest: &mut Manifest<T>) {
    let mut paths = manifest
        .delivered
        .iter()
        .filter(|(_, receipt)| matches!(receipt.kind, Kind::SharedRuleSource))
        .map(|(path, _)| path.clone())
        .chain(
            manifest
                .pending
                .iter()
                .filter(|op| matches!(op.kind, Some(Kind::SharedRuleSource)))
                .map(|op| op.path.clone()),
        )
        .collect::<BTreeSet<_>>();
    if manifest.legacy_source_following {
        // An interrupted legacy restore could already have cleared the
        // kind. Keep tool backups and their parents for restore recovery.
        paths.extend(
            manifest
                .backup
                .keys()
                .filter(|path| {
                    !manifest.delivered.contains_key(*path)
                        && !manifest.pending.iter().any(|op| op.path == **path)
                        && super::tool_for_path(path).is_none()
                        && !PERSONAL_TARGETS
                            .iter()
                            .any(|target| target.folder().starts_with(path))
                })
                .cloned(),
        );
    }
    if paths.is_empty() {
        return;
    }
    let is_old_source = |path: &Path| paths.contains(path);
    manifest.backup.retain(|path, _| !is_old_source(path));
    manifest.delivered.retain(|path, _| !is_old_source(path));
    manifest.stages.retain(|path, _| !is_old_source(path));
    manifest
        .recovery_issues
        .retain(|path, _| !is_old_source(path));
    if let Some(journal) = &mut manifest.rule_share {
        journal.attempted -= manifest
            .pending
            .iter()
            .take(journal.attempted)
            .filter(|op| is_old_source(&op.path))
            .count();
        journal.new_backups.retain(|path| !is_old_source(path));
        journal.undo_stages.retain(|path, _| !is_old_source(path));
    }
    manifest.pending.retain(|op| !is_old_source(&op.path));
}

fn skill_paths(skill: &AdoptedSkill) -> BTreeSet<PathBuf> {
    let mut paths: BTreeSet<PathBuf> = skill.locations.values().flatten().cloned().collect();
    for target in PERSONAL_TARGETS {
        for root in target.skill_roots() {
            paths.insert(Path::new(root).join(&skill.name));
        }
    }
    paths
}

/// A key check on a file at `path`, where only the resolver an owned Wenlan
/// bundle shipped before its variable was renamed is let through.
pub(super) fn path_snapshot_has_credentials(
    manifest: &Manifest,
    path: &Path,
    snap: &Snapshot,
    home: Option<&Path>,
) -> bool {
    let Snapshot::File { bytes, .. } = snap else {
        return snapshot_has_credentials(snap);
    };
    let Some(folder) = path.parent().and_then(Path::parent) else {
        return snapshot_has_credentials(snap);
    };
    let Ok(relative) = path.strip_prefix(folder) else {
        return snapshot_has_credentials(snap);
    };
    let marker_path = folder.join(".wenlan-managed");
    let marker = manifest
        .delivered
        .get(&marker_path)
        .map(|record| &record.delivered)
        .or_else(|| {
            manifest
                .pending
                .iter()
                .find(|op| op.path == marker_path)
                .map(|op| &op.desired)
        })
        .or_else(|| manifest.backup.get(&marker_path));
    let disk_marker = home.and_then(|home| std::fs::read(home.join(&marker_path)).ok());
    let marker_bytes = match marker {
        Some(Snapshot::File { bytes, .. }) => Some(bytes.as_slice()),
        _ => disk_marker.as_deref(),
    };
    !wenlan_core::rulesync_adopt::shipped_bundle_resolver(relative, bytes, marker_bytes)
        && snapshot_has_credentials(snap)
}

pub(super) fn remove_skill_paths(manifest: &mut Manifest, paths: &BTreeSet<PathBuf>) {
    let belongs = |path: &Path| paths.iter().any(|folder| path.starts_with(folder));
    manifest.backup.retain(|path, _| !belongs(path));
    manifest.delivered.retain(|path, record| {
        !belongs(path)
            || matches!(
                &record.kind,
                Kind::Rule { .. } | Kind::RuleRevocation { .. }
            )
    });
    if let Some(journal) = &mut manifest.rule_share {
        journal.attempted -= manifest
            .pending
            .iter()
            .take(journal.attempted)
            .filter(|op| belongs(&op.path))
            .count();
        journal.new_backups.retain(|path| !belongs(path));
        journal.undo_stages.retain(|path, _| !belongs(path));
    }
    manifest.pending.retain(|op| !belongs(&op.path));
    manifest.stages.retain(|path, _| !belongs(path));
    manifest.recovery_issues.retain(|path, _| !belongs(path));
    manifest.extension_paths.retain(|path| !belongs(path));
}

fn filter_key_skills(manifest: &mut Manifest, cache: &BTreeMap<String, Vec<u8>>) -> Result<()> {
    use wenlan_core::rulesync_personal::credentials::contains_credential_bytes;
    let all_paths: BTreeSet<_> = manifest
        .master
        .skills
        .iter()
        .flat_map(skill_paths)
        .collect();
    // Rule receipts retain their refusal semantics even if a malformed path
    // happens to overlap a skill folder.
    let rule_receipt_key = manifest.delivered.values().any(|record| {
        matches!(
            &record.kind,
            Kind::Rule { .. } | Kind::RuleRevocation { .. }
        ) && (snapshot_has_credentials(&record.delivered)
            || record
                .observed
                .as_ref()
                .is_some_and(snapshot_has_credentials))
    }) || manifest.pending.iter().any(|op| {
        matches!(
            &op.kind,
            Some(Kind::Rule { .. } | Kind::RuleRevocation { .. })
        ) && (snapshot_has_credentials(&op.seen) || snapshot_has_credentials(&op.desired))
    });
    ensure!(!rule_receipt_key, "The saved rules or skills setup holds text that looks like a key. Wenlan is leaving the existing backup and tool files in place.");
    let mut rules_only = manifest.clone();
    rules_only.master.skills.clear();
    remove_skill_paths(&mut rules_only, &all_paths);
    check_saved_rules_and_skills(&rules_only)?;
    let mut dropped = BTreeSet::new();
    let mut paths = BTreeSet::new();
    for skill in &manifest.master.skills {
        let folders = skill_paths(skill);
        let belongs = |path: &Path| folders.iter().any(|folder| path.starts_with(folder));
        let found = skill.files.iter().any(|(path, bytes)| {
            contains_credential_bytes(bytes)
                && !wenlan_core::rulesync_adopt::shipped_bundle_resolver(
                    path,
                    bytes,
                    skill
                        .files
                        .get(Path::new(".wenlan-managed"))
                        .map(Vec::as_slice),
                )
        }) || manifest.backup.iter().any(|(path, snap)| {
            belongs(path) && path_snapshot_has_credentials(manifest, path, snap, None)
        }) || manifest.delivered.iter().any(|(path, record)| {
            belongs(path)
                && (path_snapshot_has_credentials(manifest, path, &record.delivered, None)
                    || record.observed.as_ref().is_some_and(|snap| {
                        path_snapshot_has_credentials(manifest, path, snap, None)
                    }))
        }) || manifest.pending.iter().any(|op| {
            belongs(&op.path)
                && (path_snapshot_has_credentials(manifest, &op.path, &op.seen, None)
                    || path_snapshot_has_credentials(manifest, &op.path, &op.desired, None))
        });
        if found {
            dropped.insert(skill.name.clone());
            paths.extend(folders);
        }
    }
    if !dropped.is_empty() {
        manifest
            .master
            .skills
            .retain(|skill| !dropped.contains(&skill.name));
        remove_skill_paths(manifest, &paths);
        // Their tool folders stay as they are, outside Wenlan's care.
        manifest.unmanaged_skills.extend(paths);
        manifest.key_skills_notice.extend(dropped);
        manifest.key_skills_notice.sort();
        manifest.key_skills_notice.dedup();
        manifest.key_blobs_to_remove.extend(
            cache
                .iter()
                .filter(|(_, bytes)| contains_credential_bytes(bytes))
                .map(|(hash, _)| hash.clone()),
        );
        manifest.key_blobs_to_remove.sort();
        manifest.key_blobs_to_remove.dedup();
        manifest.key_skills_dropped = true;
    }
    Ok(())
}

pub(super) fn remove_key_blobs(root: &FileRoot, data: &Path, manifest: &Manifest) -> Result<()> {
    use wenlan_core::rulesync_personal::credentials::contains_credential_bytes;
    let mut referenced = BTreeSet::new();
    map_contents(root, manifest, None, |bytes| {
        referenced.insert(BlobHash::of(bytes).0);
        Ok(())
    })?;
    // Older copies of a dropped skill file can sit in unreferenced blobs.
    // Remove those that hold key-looking text along with the journaled ones.
    let mut hashes: BTreeSet<String> = manifest.key_blobs_to_remove.iter().cloned().collect();
    match std::fs::read_dir(data.join(BLOBS)) {
        Ok(entries) => {
            for entry in entries {
                let name = entry?.file_name();
                let Some(name) = name.to_str() else { continue };
                if referenced.contains(name) || hashes.contains(name) {
                    continue;
                }
                let Ok(path) = BlobHash(name.to_owned()).path() else {
                    continue;
                };
                // An unreadable stray file is left alone rather than
                // stopping the cleanup.
                if let Ok(Snapshot::File { bytes, .. }) = root.read_private(&path, None) {
                    if contains_credential_bytes(&bytes) {
                        hashes.insert(name.to_owned());
                    }
                }
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    for hash in &hashes {
        if referenced.contains(hash) {
            continue;
        }
        let path = BlobHash(hash.clone()).path()?;
        let seen = root.read_private(&path, None)?;
        if seen != Snapshot::Absent {
            ensure!(
                root.apply(&path, &seen, &Snapshot::Absent, false)? == ApplyOutcome::Applied,
                "personal rules blob changed during cleanup"
            );
        }
    }
    root.sync_directory(Path::new(BLOBS))?;
    Ok(())
}

fn check_saved_rules_and_skills(manifest: &Manifest) -> Result<()> {
    use wenlan_core::rulesync_personal::credentials::contains_credential_bytes;

    let master = &manifest.master;
    super::personal_rules::validate_personal_metadata(manifest)?;
    ensure!(
        master.unenrolled_overlays.iter().all(|tool| {
            master.overlays.contains_key(tool)
                && PERSONAL_TARGETS.iter().any(|target| target.id == tool)
                && !master
                    .skills
                    .iter()
                    .any(|skill| skill.targets.contains(tool))
        }),
        UnsupportedRulesyncState
    );
    let rule_text = std::iter::once(&master.shared)
        .chain(master.overlays.values())
        .chain(master.claude_imported_rules.iter().flatten())
        .chain(
            master
                .overrides
                .values()
                .flat_map(|local| [&local.base, &local.edited]),
        )
        .chain(&manifest.kept_share_rules)
        .chain(manifest.kept_shared_duplicates.values().flatten())
        .chain(
            manifest
                .authored_rules
                .values()
                .flat_map(|authored| authored.text()),
        )
        .chain(
            manifest
                .scope_reviews
                .values()
                .flat_map(|review| [&review.before, &review.after]),
        )
        .chain(
            manifest
                .delivered
                .values()
                .filter_map(|record| match &record.kind {
                    Kind::Rule { base, source, .. } => Some([base, source]),
                    _ => None,
                })
                .flatten(),
        );
    let is_rules_or_skills_path = |path: &Path| {
        PERSONAL_TARGETS.iter().any(|target| {
            path == Path::new(target.rules.destination)
                || target.skill_roots().any(|root| path.starts_with(root))
        })
    };
    let snapshots = manifest
        .backup
        .iter()
        .filter(|(path, _)| is_rules_or_skills_path(path))
        .map(|(path, original)| (Some(path.as_path()), original))
        .chain(manifest.restored_rules.values().map(|snap| (None, snap)))
        .chain(
            manifest
                .delivered
                .iter()
                .filter(|(_, record)| is_rule_or_skill(&record.kind))
                .flat_map(|(path, record)| {
                    std::iter::once((Some(path.as_path()), &record.delivered)).chain(
                        record
                            .observed
                            .iter()
                            .map(|snap| (Some(path.as_path()), snap)),
                    )
                }),
        )
        .chain(
            manifest
                .pending
                .iter()
                .filter(|op| {
                    is_rules_or_skills_path(&op.path)
                        || op.kind.as_ref().is_some_and(is_rule_or_skill)
                })
                .flat_map(|op| {
                    [
                        (Some(op.path.as_path()), &op.seen),
                        (Some(op.path.as_path()), &op.desired),
                    ]
                }),
        );
    ensure!(
        !rule_text.into_iter().any(|text| reject_secret_lines(text).is_err())
            && !master.skills.iter().any(|skill| skill.files.iter().any(|(path, bytes)| {
                contains_credential_bytes(bytes) && !wenlan_core::rulesync_adopt::shipped_bundle_resolver(path, bytes, skill.files.get(Path::new(".wenlan-managed")).map(Vec::as_slice))
            }))
            && !snapshots.into_iter().any(|(path, snap)| match path {
                Some(path) => path_snapshot_has_credentials(manifest, path, snap, None),
                None => snapshot_has_credentials(snap),
            }),
        "The saved rules or skills setup holds text that looks like a key. Wenlan is leaving the existing backup and tool files in place."
    );
    Ok(())
}

pub(super) fn save_manifest(root: &FileRoot, manifest: &Manifest) -> Result<()> {
    // A rule record the next read would refuse is never written: that would
    // leave every saved rule unreadable instead of failing this one change.
    super::personal_rules::validate_personal_metadata(manifest)?;
    let mut saved = BTreeSet::new();
    let mut added_blob = false;
    let state = map_contents(root, manifest, Some(Vec::as_slice), |bytes| {
        let hash = BlobHash::of(bytes);
        if saved.insert(hash.0.clone()) {
            let path = hash.path()?;
            match root.read_private(&path, Some(bytes))? {
                Snapshot::Absent => {
                    let desired = Snapshot::file(bytes.clone());
                    ensure!(
                        root.apply(&path, &Snapshot::Absent, &desired, false)?
                            == ApplyOutcome::Applied,
                        "personal rules blob changed while saving"
                    );
                    added_blob = true;
                }
                Snapshot::File { bytes: current, .. } if current == *bytes => (),
                _ => bail!("damaged personal rules blob"),
            }
        }
        Ok(hash)
    })?;
    if added_blob {
        root.sync_directory(Path::new(BLOBS))?;
        root.sync_directory(Path::new(""))?;
    }
    let path = Path::new(MANIFEST);
    let seen = root.read(path, false)?;
    let next = Snapshot::file(serde_json::to_vec(&StoredSetup {
        format: FORMAT,
        state,
    })?);
    ensure!(
        root.apply(path, &seen, &next, false)? == ApplyOutcome::Applied,
        "personal rules state changed during the operation"
    );
    root.sync_directory(Path::new(""))?;
    #[cfg(test)]
    super::MANIFEST_SAVES.set(super::MANIFEST_SAVES.get() + 1);
    Ok(())
}

fn map_contents<From, To>(
    root: &FileRoot,
    manifest: &Manifest<From>,
    settings_bytes: Option<fn(&From) -> &[u8]>,
    mut map: impl FnMut(&From) -> Result<To>,
) -> Result<Manifest<To>> {
    let master = &manifest.master;
    let skills = master
        .skills
        .iter()
        .map(|skill| {
            let files = skill
                .files
                .iter()
                .map(|(path, bytes)| Ok((path.clone(), map(bytes)?)))
                .collect::<Result<_>>()?;
            Ok(AdoptedSkill {
                name: skill.name.clone(),
                shared: skill.shared,
                targets: skill.targets.clone(),
                locations: skill.locations.clone(),
                files,
                upstream: skill.upstream.clone(),
            })
        })
        .collect::<Result<_>>()?;
    let flowed_skill_updates = manifest
        .flowed_skill_updates
        .iter()
        .map(|flowed| {
            Ok(super::skill_update::Flowed {
                id: flowed.id.clone(),
                source: flowed.source.clone(),
                name: flowed.name.clone(),
                from: flowed.from.clone(),
                to: flowed.to.clone(),
                before: flowed
                    .before
                    .iter()
                    .map(|(path, bytes)| Ok((path.clone(), map(bytes)?)))
                    .collect::<Result<_>>()?,
                tools: flowed.tools.clone(),
                at: flowed.at,
            })
        })
        .collect::<Result<_>>()?;
    // Only journal and delivery snapshots are comparisons. Never substitute
    // a digest for the original file that restore or Undo writes.
    let mut map_snapshot = |snapshot: &Snapshot<From>, settings: Option<&Path>| {
        if let (Some(as_bytes), Some(path), Snapshot::File { bytes, mode }) =
            (settings_bytes, settings, snapshot)
        {
            let bytes = as_bytes(bytes);
            if contains_key(path, bytes) {
                let hmac = settings_mac(root.path(), true).map(|mut mac| {
                    mac.update(bytes);
                    mac.finalize().into_bytes().into()
                });
                return Ok(Snapshot::SettingsDigest {
                    hmac,
                    state_dir: root.path().to_owned(),
                    mode: *mode,
                });
            }
        }
        Ok::<_, anyhow::Error>(match snapshot {
            Snapshot::SettingsDigest { hmac, mode, .. } => Snapshot::SettingsDigest {
                hmac: *hmac,
                state_dir: root.path().to_owned(),
                mode: *mode,
            },
            Snapshot::Absent => Snapshot::Absent,
            Snapshot::Directory { mode } => Snapshot::Directory { mode: *mode },
            Snapshot::File { bytes, mode } => Snapshot::File {
                bytes: map(bytes)?,
                mode: *mode,
            },
            Snapshot::Symlink { target, directory } => Snapshot::Symlink {
                target: target.clone(),
                directory: *directory,
            },
        })
    };
    let sent_tool_changes = manifest
        .sent_tool_changes
        .iter()
        .map(|sent| {
            Ok(super::tool_change::Sent {
                id: sent.id.clone(),
                name: sent.name.clone(),
                tool: sent.tool.clone(),
                tools: sent.tools.clone(),
                copies: sent
                    .copies
                    .iter()
                    .map(|(path, wrote, before)| {
                        Ok((
                            path.clone(),
                            map_snapshot(wrote, None)?,
                            map_snapshot(before, None)?,
                        ))
                    })
                    .collect::<Result<_>>()?,
                at: sent.at,
            })
        })
        .collect::<Result<_>>()?;
    Ok(Manifest {
        master: PersonalMaster {
            read_when_needed: master.read_when_needed.clone(),
            shared: master.shared.clone(),
            overlays: master.overlays.clone(),
            unenrolled_overlays: master.unenrolled_overlays.clone(),
            kept_own_rule_files: master.kept_own_rule_files.clone(),
            claude_imported_rules: master.claude_imported_rules.clone(),
            codex_sync_replaced: master.codex_sync_replaced,
            skills,
            overrides: master.overrides.clone(),
        },
        skill_share_undo: manifest.skill_share_undo.clone(),
        skill_found_in: manifest.skill_found_in.clone(),
        skill_keep_only: manifest.skill_keep_only.clone(),
        skill_share_reasons: manifest.skill_share_reasons.clone(),
        skill_share_reason_versions: manifest.skill_share_reason_versions.clone(),
        bring_in_rule_undo: manifest.bring_in_rule_undo.clone(),
        personal_rule_origins: manifest.personal_rule_origins.clone(),
        personal_rule_history: manifest.personal_rule_history.clone(),
        personal_rule_journal: manifest.personal_rule_journal.clone(),
        page_rules: manifest.page_rules,
        page_rules_rechecked: manifest.page_rules_rechecked,
        how_i_work_heading_kept: manifest.how_i_work_heading_kept,
        legacy_source_following: manifest.legacy_source_following,
        rule_import_notice_pending: manifest.rule_import_notice_pending,
        team_rules_moved_notice_pending: manifest.team_rules_moved_notice_pending,
        key_skills_notice: manifest.key_skills_notice.clone(),
        key_blobs_to_remove: manifest.key_blobs_to_remove.clone(),
        key_skills_dropped: false,
        imported_rule_paths: manifest.imported_rule_paths.clone(),
        kept_written_parts: manifest.kept_written_parts.clone(),
        backup: manifest
            .backup
            .iter()
            .map(|(path, snap)| Ok((path.clone(), map_snapshot(snap, None)?)))
            .collect::<Result<_>>()?,
        authored_rules: manifest.authored_rules.clone(),
        rule_origins_tracked: manifest.rule_origins_tracked,
        restored_rules: manifest
            .restored_rules
            .iter()
            .map(|(path, snap)| Ok((path.clone(), map_snapshot(snap, None)?)))
            .collect::<Result<_>>()?,
        left_rule_files: manifest.left_rule_files.clone(),
        restored_tool_file_fingerprints: manifest.restored_tool_file_fingerprints.clone(),
        #[cfg(windows)]
        windows_backup_owners: manifest.windows_backup_owners.clone(),
        delivered: manifest
            .delivered
            .iter()
            .map(|(path, delivery)| {
                let settings = matches!(delivery.kind, Kind::Settings).then_some(path.as_path());
                Ok((
                    path.clone(),
                    Delivery {
                        kind: delivery.kind.clone(),
                        delivered: map_snapshot(&delivery.delivered, settings)?,
                        observed: delivery
                            .observed
                            .as_ref()
                            .map(|snap| map_snapshot(snap, settings))
                            .transpose()?,
                        reviewed: delivery.reviewed,
                        at: delivery.at,
                        rule_revision: delivery.rule_revision.clone(),
                    },
                ))
            })
            .collect::<Result<_>>()?,
        pending: manifest
            .pending
            .iter()
            .map(|op| {
                // Restore operations have no kind, but still have a delivery.
                let kind = op
                    .kind
                    .as_ref()
                    .or_else(|| manifest.delivered.get(&op.path).map(|d| &d.kind));
                let settings = matches!(kind, Some(Kind::Settings)).then_some(op.path.as_path());
                Ok(Pending {
                    path: op.path.clone(),
                    seen: map_snapshot(&op.seen, settings)?,
                    desired: map_snapshot(&op.desired, settings)?,
                    kind: op.kind.clone(),
                    allow_link: op.allow_link,
                })
            })
            .collect::<Result<_>>()?,
        stages: manifest.stages.clone(),
        rule_share: manifest.rule_share.clone(),
        recovery_issues: manifest.recovery_issues.clone(),
        adopted: manifest.adopted,
        extension_paths: manifest.extension_paths.clone(),
        settings_only: manifest.settings_only,
        settings_batch: manifest.settings_batch.clone(),
        personal_settings: manifest.personal_settings.clone(),
        registry_skipped: manifest.registry_skipped.clone(),
        team_skills_held: manifest.team_skills_held.clone(),
        team_skills_yours_in: manifest.team_skills_yours_in.clone(),
        unmanaged_skills: manifest.unmanaged_skills.clone(),
        unmanaged_personal_files: manifest.unmanaged_personal_files.clone(),
        worktree_writes: manifest.worktree_writes.clone(),
        scope_reviews: manifest.scope_reviews.clone(),
        shared_rule_proposals: manifest.shared_rule_proposals.clone(),
        scope_review_heads: manifest.scope_review_heads.clone(),
        dismissed_skill_updates: manifest.dismissed_skill_updates.clone(),
        flowed_skill_updates,
        sent_tool_changes,
        shared_rule_lines: manifest.shared_rule_lines.clone(),
        kept_share_rules: manifest.kept_share_rules.clone(),
        kept_shared_duplicates: manifest.kept_shared_duplicates.clone(),
        auto_changes: manifest.auto_changes.clone(),
        auto_undone: manifest.auto_undone.clone(),
        credentials: manifest.credentials.clone(),
        delivery_issues: manifest.delivery_issues.clone(),
        keys: manifest.keys.clone(),
    })
}
